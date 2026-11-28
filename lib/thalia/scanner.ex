defmodule Thalia.Scanner do
  @moduledoc """
  """
  use GenServer

  alias Thalia.Libraries
  alias Thalia.Libraries.Scan

  alias Thalia.Scanner

  alias Thalia.Repo

  import Ecto.Changeset
  import Ecto.Query

  def start_link(_opts) do
    GenServer.start_link(__MODULE__, :ok, name: __MODULE__)
  end

  def start_scan(library_id), do: GenServer.call(__MODULE__, {:start, library_id})
  def cancel_scan(library_id), do: GenServer.call(__MODULE__, {:cancel, library_id})

  def list_scans, do: GenServer.call(__MODULE__, :list)

  @impl true
  def init(:ok) do
    Repo.update_all(
      from(s in Scan,
        where: s.status in [:queued, :running]
      ),
      set: [
        status: :failed,
        error: "Server stopped during scanning",
        finished_at: DateTime.utc_now()
      ]
    )

    {:ok, %{running: nil, queue: :queue.new()}}
  end

  @impl true
  def handle_call({:start, library_id}, _from, state) do
    if scanning?(state, library_id) do
      {:reply, {:error, :already_scanning}, state}
    else
      scan =
        Repo.insert!(%Scan{
          library_id: library_id,
          status: :queued,
          queued_at: DateTime.utc_now()
        })

      Libraries.broadcast_scan(scan)

      state = %{state | queue: :queue.in(scan, state.queue)} |> run_next()
      {:reply, {:ok, scan}, state}
    end
  end

  @impl true
  def handle_call({:cancel, library_id}, _from, state) do
    case state.running do
      %{scan: %Scan{library_id: ^library_id}, task: task} ->
        Task.Supervisor.terminate_child(Thalia.ScanSupervisor, task.pid)
        Process.demonitor(task.ref, [:flush])
        {:reply, :ok, finish(state, {:cancelled, "Cancelled"})}

      _other ->
        {:reply, :ok, cancel_queued(state, library_id)}
    end
  end

  def handle_call(:list, _from, state) do
    running = if state.running, do: [state.running.scan], else: []
    {:reply, running ++ :queue.to_list(state.queue), state}
  end

  @impl true
  def handle_info({ref, result}, %{running: %{task: %Task{ref: ref}}} = state) do
    # The task also sends a :DOWN message when it exits. We already have the result, so drop it.
    Process.demonitor(ref, [:flush])
    {:noreply, finish(state, result)}
  end

  # The task crashed. async_nolink means the crash didn't take us down too;
  # it arrives here as an ordinary message.
  def handle_info(
        {:DOWN, ref, :process, _pid, reason},
        %{running: %{task: %Task{ref: ref}}} = state
      ) do
    {:noreply, finish(state, {:failed, Exception.format_exit(reason)})}
  end

  defp scanning?(state, library_id) do
    running? = match?(%{scan: %Scan{library_id: ^library_id}}, state.running)
    queued? = Enum.any?(:queue.to_list(state.queue), &(&1.library_id == library_id))
    running? or queued?
  end

  # Drops the library's queued scan, if it has one, saving it as cancelled.
  defp cancel_queued(state, library_id) do
    case Enum.find(:queue.to_list(state.queue), &(&1.library_id == library_id)) do
      nil ->
        state

      scan ->
        scan
        |> change(status: :cancelled, error: "Cancelled", finished_at: DateTime.utc_now())
        |> Repo.update!()
        |> Libraries.broadcast_scan()

        %{state | queue: :queue.filter(&(&1.id != scan.id), state.queue)}
    end
  end

  # Starts the next queued scan, if nothing is running.
  defp run_next(%{running: nil} = state) do
    case :queue.out(state.queue) do
      {{:value, scan}, rest} ->
        scan = change(scan, status: :running, started_at: DateTime.utc_now()) |> Repo.update!()
        Libraries.broadcast_scan(scan)

        # Runs in its own process. Not linked to this one, but monitored.
        task =
          Task.Supervisor.async_nolink(Thalia.ScanSupervisor, fn -> Scanner.Run.run(scan) end)

        %{state | queue: rest, running: %{task: task, scan: scan}}

      {:empty, _queue} ->
        state
    end
  end

  defp run_next(state), do: state

  @counters [
    :files_found,
    :files_added,
    :files_updated,
    :files_unchanged,
    :files_removed,
    :files_failed,
    :keyframes_total,
    :keyframes_done
  ]

  defp finish(%{running: %{scan: scan}} = state, result) do
    finished_at = DateTime.utc_now()

    scan =
      case result do
        {:ok, %Scan{} = done} ->
          changes =
            done
            |> Map.take(@counters)
            |> Map.merge(%{status: :completed, finished_at: finished_at})

          change(scan, changes)

        {status, message} ->
          change(scan, status: status, error: message, finished_at: finished_at)
      end

    scan = Repo.update!(scan)
    Libraries.broadcast_scan(scan)
    run_next(%{state | running: nil})
  end
end
