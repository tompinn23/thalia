defmodule Thalia.Metadata.Refresher do
  @moduledoc """
  Runs admins' "refresh metadata" (`Thalia.Metadata.Refresh.refresh_all/1`) in the
  background, one per library at a time, and tells subscribers how each went:

      {:metadata_refresh, library_id, :running}
      {:metadata_refresh, library_id, {:done, Refresh.result()}}
      {:metadata_refresh, library_id, {:failed, message}}

  A refresh runs in its own process, monitored but not linked, like a scan: one that
  crashes is reported as failed. One may run alongside a scan's own refresh of the same
  library; both write the same answers. `status/0` is what the Tasks page shows: what's
  running, how far along, and the latest failures.
  """
  use GenServer

  alias Thalia.Metadata.Refresh

  @topic "metadata_refreshes"
  @failures_kept 20

  @type running :: %{
          library_id: integer(),
          started_at: DateTime.t(),
          done: non_neg_integer(),
          total: non_neg_integer()
        }
  @type failure :: %{library_id: integer(), message: String.t(), at: DateTime.t()}

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "Starts refreshing the library. `{:error, :already_refreshing}` when it is."
  @spec start(integer()) :: :ok | {:error, :already_refreshing}
  def start(library_id), do: GenServer.call(__MODULE__, {:start, library_id})

  @doc "Stops refreshing the library, if it is, without telling subscribers."
  @spec cancel(integer()) :: :ok
  def cancel(library_id), do: GenServer.call(__MODULE__, {:cancel, library_id})

  @doc "The libraries being refreshed."
  @spec running() :: [integer()]
  def running, do: GenServer.call(__MODULE__, :running)

  @doc "The refreshes running, oldest first, and the latest failures, newest first."
  @spec status() :: %{running: [running()], failed: [failure()]}
  def status, do: GenServer.call(__MODULE__, :status)

  @doc "Subscribes the caller to `{:metadata_refresh, library_id, status}` messages."
  def subscribe, do: Phoenix.PubSub.subscribe(Thalia.PubSub, @topic)

  # The state: %{running: %{task ref => running() plus the task's pid}, failed: [failure()]}
  @impl true
  def init(:ok), do: {:ok, %{running: %{}, failed: []}}

  @impl true
  def handle_call({:start, library_id}, _from, state) do
    if Enum.any?(state.running, fn {_ref, refresh} -> refresh.library_id == library_id end) do
      {:reply, {:error, :already_refreshing}, state}
    else
      refresher = self()

      task =
        Task.Supervisor.async_nolink(Thalia.ScanSupervisor, fn ->
          Refresh.refresh_all(library_id, fn done, total ->
            send(refresher, {:progress, library_id, done, total})
          end)
        end)

      refresh = %{
        library_id: library_id,
        pid: task.pid,
        started_at: DateTime.utc_now(),
        done: 0,
        total: 0
      }

      broadcast(library_id, :running)
      {:reply, :ok, put_in(state.running[task.ref], refresh)}
    end
  end

  def handle_call({:cancel, library_id}, _from, state) do
    case Enum.find(state.running, fn {_ref, refresh} -> refresh.library_id == library_id end) do
      nil ->
        {:reply, :ok, state}

      {ref, refresh} ->
        Task.Supervisor.terminate_child(Thalia.ScanSupervisor, refresh.pid)
        Process.demonitor(ref, [:flush])
        {:reply, :ok, %{state | running: Map.delete(state.running, ref)}}
    end
  end

  def handle_call(:running, _from, state),
    do: {:reply, Enum.map(state.running, fn {_ref, refresh} -> refresh.library_id end), state}

  def handle_call(:status, _from, state) do
    running =
      state.running
      |> Map.values()
      |> Enum.map(&Map.delete(&1, :pid))
      |> Enum.sort_by(& &1.started_at, DateTime)

    {:reply, %{running: running, failed: state.failed}, state}
  end

  @impl true
  def handle_info({:progress, library_id, done, total}, state) do
    # A progress message can arrive after its refresh was cancelled: there's nothing to update.
    running =
      Map.new(state.running, fn
        {ref, %{library_id: ^library_id} = refresh} ->
          {ref, %{refresh | done: done, total: total}}

        other ->
          other
      end)

    {:noreply, %{state | running: running}}
  end

  def handle_info({ref, result}, state) when is_map_key(state.running, ref) do
    # The task also sends a :DOWN message when it exits. We already have the result, so drop it.
    Process.demonitor(ref, [:flush])
    {%{library_id: library_id}, running} = Map.pop!(state.running, ref)
    broadcast(library_id, {:done, result})
    {:noreply, %{state | running: running}}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, state)
      when is_map_key(state.running, ref) do
    {%{library_id: library_id}, running} = Map.pop!(state.running, ref)
    message = Exception.format_exit(reason)
    failure = %{library_id: library_id, message: message, at: DateTime.utc_now()}
    broadcast(library_id, {:failed, message})

    {:noreply,
     %{state | running: running, failed: Enum.take([failure | state.failed], @failures_kept)}}
  end

  defp broadcast(library_id, status) do
    Phoenix.PubSub.broadcast(Thalia.PubSub, @topic, {:metadata_refresh, library_id, status})
  end
end
