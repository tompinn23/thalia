defmodule Thalia.Trickplay.Queue do
  @moduledoc """
  Makes trickplay thumbnails (`Thalia.Trickplay`) in the background, so a request never waits
  for ffmpeg. Files wait in a queue, and up to `workers` of them are made at once, each by its
  own ffmpeg at lower priority (see `Thalia.FFmpeg`).

  What gets queued: the files without thumbnails of libraries with `auto_trickplay` on, when
  `Thalia.NightlyWindow` opens (`queue_due/0`; checked once a minute), and whatever an admin
  asks for (`queue_library/1`), at once, auto trickplay or not. When the window closes the files
  still waiting are dropped; those being made finish. A file ffmpeg failed on is left out of the
  nightly queueing, restarts included, until it changes; `queue_library/1` retries it.

  Each file's outcome is broadcast on `subscribe/0`'s topic:

      {:trickplay, file_id, :made | :unavailable | {:failed, message}}

  `config :thalia, :trickplay` takes `enabled: false` (nothing is queued or made) and
  `workers:` (default: half the cores, one to four), besides `Thalia.Trickplay`'s settings.
  """
  use GenServer

  import Ecto.Query

  require Logger

  alias Thalia.Media.{Item, Library, MediaFile}
  alias Thalia.Repo
  alias Thalia.Trickplay
  alias Thalia.Trickplay.Failure

  @topic "trickplay"
  @next_shown 10
  @failures_shown 20

  @type label :: %{title: String.t(), subtitle: String.t() | nil}

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "False when `config :thalia, :trickplay, enabled: false`."
  @spec enabled?() :: boolean()
  def enabled?, do: Keyword.get(Application.get_env(:thalia, :trickplay, []), :enabled, true)

  @doc """
  Queues the library's files that have no thumbnails, whether or not it has auto trickplay on,
  retrying those ffmpeg failed on. Returns how many were queued: files made, queued or being
  made already don't count.
  """
  @spec queue_library(integer()) :: {:ok, non_neg_integer()} | {:error, :trickplay_disabled}
  def queue_library(library_id) do
    if enabled?() do
      files = unmade(library_id)
      Repo.delete_all(from f in Failure, where: f.file_id in ^Enum.map(files, & &1.id))
      {:ok, GenServer.call(__MODULE__, {:queue, Enum.map(files, & &1.id)})}
    else
      {:error, :trickplay_disabled}
    end
  end

  @doc """
  Queues the files of every library with auto trickplay on that have no thumbnails and haven't
  failed as they are now: what the nightly window does as it opens. Returns how many were
  queued.
  """
  @spec queue_due() :: non_neg_integer()
  def queue_due do
    failed = MapSet.new(current_failures(), & &1.file_id)

    ids =
      from(l in Library, where: l.auto_trickplay, select: l.id)
      |> Repo.all()
      |> Enum.flat_map(&unmade/1)
      |> Enum.map(& &1.id)
      |> Enum.reject(&MapSet.member?(failed, &1))

    GenServer.call(__MODULE__, {:queue, ids})
  end

  @doc "Drops the files waiting; those being made carry on. Returns how many were dropped."
  @spec clear() :: non_neg_integer()
  def clear, do: GenServer.call(__MODULE__, :clear)

  @doc "Subscribes the caller to `{:trickplay, file_id, outcome}` messages."
  def subscribe, do: Phoenix.PubSub.subscribe(Thalia.PubSub, @topic)

  @doc "What's running, waiting and failed: the API's `TrickplayStatus`."
  @spec status() :: map()
  def status do
    state = GenServer.call(__MODULE__, :state)
    next = state.queue |> :queue.to_list() |> Enum.take(@next_shown)
    failures = current_failures(@failures_shown)
    running = state.running |> Map.values() |> Enum.sort_by(& &1.started_at, DateTime)
    labels = labels(next ++ Enum.map(running, & &1.file_id) ++ Enum.map(failures, & &1.file_id))

    %{
      enabled: state.enabled,
      workers: state.workers,
      queued: :queue.len(state.queue),
      next: for(id <- next, label = labels[id], do: Map.put(label, :file_id, id)),
      running:
        for(
          run <- running,
          do:
            run
            |> Map.take([:file_id, :started_at, :done, :total])
            |> Map.merge(labels[run.file_id] || label(nil))
        ),
      completed: state.completed,
      batch_done: state.batch_done,
      batch_total: max(state.batch_total, state.batch_done),
      failed:
        for failure <- failures do
          (labels[failure.file_id] || label(nil))
          |> Map.merge(%{
            file_id: failure.file_id,
            path: failure.file.path,
            message: failure.message,
            at: failure.failed_at
          })
        end
    }
  end

  # The library's probed files without thumbnails.
  defp unmade(library_id) do
    from(f in MediaFile,
      where: f.library_id == ^library_id and is_nil(f.probe_error),
      order_by: f.path
    )
    |> Repo.all()
    |> Enum.reject(&Trickplay.ready?/1)
  end

  # Failures of files that haven't changed since, newest first.
  defp current_failures(limit \\ nil) do
    from(t in Failure,
      join: f in assoc(t, :file),
      on: f.size_bytes == t.size_bytes and f.mtime == t.mtime,
      order_by: [desc: t.failed_at],
      preload: [file: f]
    )
    |> then(&if(limit, do: limit(&1, ^limit), else: &1))
    |> Repo.all()
  end

  # What each file is of: the movie, or the show and "S01E02 · Title" for an episode. A file
  # the organizer hasn't matched is labelled with its name. Files gone since are left out.
  defp labels(file_ids) do
    from(f in MediaFile,
      left_join: l in "item_files",
      on: l.file_id == f.id,
      left_join: i in Item,
      on: i.id == l.item_id,
      left_join: season in Item,
      on: season.id == i.parent_id,
      left_join: show in Item,
      on: show.id == season.parent_id,
      where: f.id in ^Enum.uniq(file_ids),
      select: {f.id, f.path, i.type, i.title, i.season_number, i.episode_number, show.title}
    )
    |> Repo.all()
    |> Enum.reduce(%{}, fn {id, path, type, title, season, episode, show}, labels ->
      Map.put_new(labels, id, label({path, type, title, season, episode, show}))
    end)
  end

  defp label(nil), do: %{title: "Unknown file", subtitle: nil}
  defp label({path, nil, _, _, _, _}), do: %{title: Path.basename(path), subtitle: nil}

  defp label({_path, :episode, title, season, episode, show}) do
    number = "S#{pad(season)}E#{pad(episode)}"
    %{title: show || title, subtitle: if(title, do: "#{number} · #{title}", else: number)}
  end

  defp label({_path, _type, title, _, _, _}), do: %{title: title, subtitle: nil}

  defp pad(nil), do: "??"
  defp pad(n), do: n |> Integer.to_string() |> String.pad_leading(2, "0")

  # --- the server --------------------------------------------------------------------------

  # queue: file ids waiting. pending: those waiting or being made, so none is queued twice.
  # running: task ref => %{file_id, pid, started_at, done, total}. batch_*: the files queued
  # since the queue last ran dry, and how many of them are finished (made, skipped or failed).
  # window_opened: when the nightly window the files were last queued in opened, nil outside
  # it, so each window queues them once.
  @impl true
  def init(:ok) do
    enabled = enabled?()
    if enabled, do: send(self(), :window_check), else: Logger.info("Trickplay is turned off")

    {:ok,
     %{
       enabled: enabled,
       workers: workers(),
       queue: :queue.new(),
       pending: MapSet.new(),
       running: %{},
       completed: 0,
       batch_done: 0,
       batch_total: 0,
       window_opened: nil
     }}
  end

  @impl true
  def handle_call({:queue, ids}, _from, state) do
    {count, state} = queue(state, ids)
    {:reply, count, state}
  end

  def handle_call(:clear, _from, state) do
    {dropped, state} = drop_waiting(state)
    if dropped > 0, do: Logger.info("Dropped #{dropped} file(s) from the trickplay queue")
    {:reply, dropped, state}
  end

  def handle_call(:state, _from, state), do: {:reply, state, state}

  @impl true
  def handle_info(:window_check, state) do
    Process.send_after(self(), :window_check, :timer.minutes(1))
    {:noreply, check_window(state, Thalia.NightlyWindow.opened_at())}
  end

  def handle_info({:progress, pid, done, total}, state) do
    running =
      Map.new(state.running, fn
        {ref, %{pid: ^pid} = run} -> {ref, %{run | done: done, total: total}}
        other -> other
      end)

    {:noreply, %{state | running: running}}
  end

  def handle_info({ref, outcome}, state) when is_map_key(state.running, ref) do
    # The task also sends a :DOWN message when it exits. We already have the result, so drop it.
    Process.demonitor(ref, [:flush])
    {:noreply, finish(state, ref, outcome)}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, state)
      when is_map_key(state.running, ref) do
    message = Exception.format_exit(reason)
    Logger.error("Trickplay for file #{state.running[ref].file_id} crashed: #{message}")
    {:noreply, finish(state, ref, {:failed, message})}
  end

  defp check_window(%{window_opened: opened} = state, opened), do: state

  defp check_window(state, nil) do
    {dropped, state} = drop_waiting(state)
    Logger.info("Trickplay window closed: dropped #{dropped} waiting file(s)")
    %{state | window_opened: nil}
  end

  # Queued from a task, as queue_due/0 calls this server.
  defp check_window(state, opened) do
    Logger.info("Trickplay window open: queueing files without thumbnails")
    Task.Supervisor.start_child(Thalia.ScanSupervisor, &queue_due/0)
    %{state | window_opened: opened}
  end

  # Drops the files waiting; those being made carry on.
  defp drop_waiting(state) do
    dropped = :queue.to_list(state.queue)

    {length(dropped),
     %{
       state
       | queue: :queue.new(),
         pending: MapSet.difference(state.pending, MapSet.new(dropped)),
         batch_total: state.batch_total - length(dropped)
     }}
  end

  defp queue(state, ids) do
    # A new batch: progress counts from here.
    state =
      if MapSet.size(state.pending) == 0,
        do: %{state | batch_done: 0, batch_total: 0},
        else: state

    new = ids |> Enum.uniq() |> Enum.reject(&MapSet.member?(state.pending, &1))
    if new != [], do: Logger.info("Queued #{length(new)} file(s) for trickplay")

    state = %{
      state
      | queue: Enum.reduce(new, state.queue, &:queue.in/2),
        pending: MapSet.union(state.pending, MapSet.new(new)),
        batch_total: state.batch_total + length(new)
    }

    {length(new), start_workers(state)}
  end

  defp finish(state, ref, outcome) do
    {%{file_id: file_id}, running} = Map.pop!(state.running, ref)
    Phoenix.PubSub.broadcast(Thalia.PubSub, @topic, {:trickplay, file_id, outcome})

    start_workers(%{
      state
      | running: running,
        pending: MapSet.delete(state.pending, file_id),
        completed: state.completed + if(outcome == :made, do: 1, else: 0),
        batch_done: state.batch_done + 1
    })
  end

  defp start_workers(state) do
    with true <- map_size(state.running) < state.workers,
         {{:value, file_id}, rest} <- :queue.out(state.queue) do
      parent = self()

      task =
        Task.Supervisor.async_nolink(Thalia.ScanSupervisor, fn ->
          make(file_id, &send(parent, {:progress, self(), &1, &2}))
        end)

      run = %{file_id: file_id, pid: task.pid, started_at: DateTime.utc_now(), done: 0, total: 0}
      start_workers(%{state | queue: rest, running: Map.put(state.running, task.ref, run)})
    else
      _ -> state
    end
  end

  # Runs in the worker's task.
  defp make(file_id, progress) do
    case Repo.get(MediaFile, file_id) do
      nil ->
        :unavailable

      file ->
        started = System.monotonic_time(:millisecond)

        case Trickplay.generate(file, progress) do
          :ok ->
            Repo.delete_all(from f in Failure, where: f.file_id == ^file_id)
            elapsed = System.monotonic_time(:millisecond) - started
            Logger.info("Trickplay for #{file.path} made in #{elapsed} ms")
            :made

          {:error, {:unavailable, message}} ->
            Logger.debug("No trickplay for #{file.path}: #{message}")
            :unavailable

          {:error, {:failed, message}} ->
            Logger.warning("Trickplay for #{file.path} failed: #{message}")

            Repo.insert!(
              %Failure{
                file_id: file_id,
                size_bytes: file.size_bytes,
                mtime: file.mtime,
                message: message,
                failed_at: DateTime.utc_now(:second)
              },
              on_conflict: {:replace_all_except, [:file_id]},
              conflict_target: :file_id
            )

            {:failed, message}
        end
    end
  end

  # Half the cores, from one to four: they run niced, but each is a whole ffmpeg decoding a film.
  defp workers do
    config = Application.get_env(:thalia, :trickplay, [])
    Keyword.get(config, :workers, System.schedulers_online() |> div(2) |> max(1) |> min(4))
  end
end
