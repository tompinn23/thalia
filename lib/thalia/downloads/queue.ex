defmodule Thalia.Downloads.Queue do
  @moduledoc """
  Makes downloads in the background, oldest first, `workers` at a time (default 1: encoding
  is heavy, and playback comes first), each in a task under `Thalia.Downloads.Tasks` running
  `Thalia.Downloads.Worker.make/1`.

  The queue is the downloads table: as it starts, downloads that were being made when the
  server stopped are queued again, and files in `<data_dir>/downloads` no download has any
  more are deleted.

  `config :thalia, :downloads` takes `enabled: false` (downloads are queued but never made;
  the tests make them with `Thalia.Downloads.Worker.make/1`) and `workers:`.
  """
  use GenServer

  import Ecto.Query

  require Logger

  alias Thalia.Downloads
  alias Thalia.Downloads.{Download, Worker}
  alias Thalia.Repo

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "False when `config :thalia, :downloads, enabled: false`."
  @spec enabled?() :: boolean()
  def enabled?, do: Keyword.get(config(), :enabled, true)

  defp config, do: Application.get_env(:thalia, :downloads, [])

  @doc "Queues a download (already saved as `:queued`)."
  @spec enqueue(String.t()) :: :ok
  def enqueue(id), do: GenServer.cast(__MODULE__, {:enqueue, id})

  @doc "Drops a download from the queue, stopping it if it's being made."
  @spec cancel(String.t()) :: :ok
  def cancel(id), do: GenServer.call(__MODULE__, {:cancel, id})

  @impl true
  def init(:ok) do
    enabled = enabled?()
    if enabled, do: send(self(), :resume)

    {:ok,
     %{
       enabled: enabled,
       workers: Keyword.get(config(), :workers, 1),
       queue: :queue.new(),
       # download id => task
       running: %{}
     }}
  end

  @impl true
  def handle_cast({:enqueue, _id}, %{enabled: false} = state), do: {:noreply, state}

  def handle_cast({:enqueue, id}, state) do
    if Map.has_key?(state.running, id) or :queue.member(id, state.queue),
      do: {:noreply, state},
      else: {:noreply, start_next(%{state | queue: :queue.in(id, state.queue)})}
  end

  @impl true
  def handle_call({:cancel, id}, _from, state) do
    state = %{state | queue: :queue.delete(id, state.queue)}

    state =
      case Map.pop(state.running, id) do
        {nil, _running} ->
          state

        {task, running} ->
          Process.demonitor(task.ref, [:flush])
          Task.Supervisor.terminate_child(Thalia.Downloads.Tasks, task.pid)
          Logger.info("Download #{String.slice(id, 0, 8)} cancelled")
          start_next(%{state | running: running})
      end

    {:reply, :ok, state}
  end

  @impl true
  def handle_info(:resume, state) do
    {requeued, _} =
      from(d in Download, where: d.status == :running)
      |> Repo.update_all(set: [status: :queued, progress: 0.0])

    ids =
      from(d in Download,
        where: d.status == :queued,
        order_by: [d.created_at, d.id],
        select: d.id
      )
      |> Repo.all()

    if ids != [],
      do: Logger.info("Downloads: #{length(ids)} to make (#{requeued} cut short by a restart)")

    sweep()
    {:noreply, start_next(%{state | queue: :queue.from_list(ids)})}
  end

  # A task finished: Worker.make/1 recorded how it went.
  def handle_info({ref, _result}, state) when is_reference(ref) do
    Process.demonitor(ref, [:flush])
    {:noreply, state |> drop_task(ref) |> start_next()}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, state) do
    case Enum.find(state.running, fn {_id, task} -> task.ref == ref end) do
      {id, _task} ->
        Logger.error("Download #{String.slice(id, 0, 8)} crashed: #{inspect(reason)}")

        with %Download{} = download <- Repo.get(Download, id) do
          File.rm_rf(Downloads.work_dir(id))
          Downloads.update(download, status: :failed, error: "The server failed making it")
        end

      nil ->
        :ok
    end

    {:noreply, state |> drop_task(ref) |> start_next()}
  end

  defp drop_task(state, ref) do
    running = state.running |> Enum.reject(fn {_id, task} -> task.ref == ref end) |> Map.new()
    %{state | running: running}
  end

  defp start_next(state) do
    with true <- map_size(state.running) < state.workers,
         {{:value, id}, queue} <- :queue.out(state.queue) do
      task = Task.Supervisor.async_nolink(Thalia.Downloads.Tasks, fn -> Worker.make(id) end)
      start_next(%{state | queue: queue, running: Map.put(state.running, id, task)})
    else
      _ -> state
    end
  end

  # Files and working directories no download has: left by deletes during a crash.
  defp sweep do
    dir = Downloads.dir()

    case File.ls(dir) do
      {:ok, names} ->
        ids = MapSet.new(Repo.all(from d in Download, select: d.id))

        for name <- names,
            id = name |> String.split(".", parts: 2) |> hd(),
            not MapSet.member?(ids, id) do
          Logger.info("Downloads: deleting #{name}, which no download has")
          File.rm_rf!(Path.join(dir, name))
        end

        :ok

      {:error, _} ->
        :ok
    end
  end
end
