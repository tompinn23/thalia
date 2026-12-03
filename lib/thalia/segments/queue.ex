defmodule Thalia.Segments.Queue do
  @moduledoc """
  Runs `Thalia.Segments.Detector` in the background, one library at a time, as nightly
  maintenance. `config :thalia, :segments` takes:

    * `window: {from, to}` - `Time`s of the server's local time, which may span midnight. When
      the window opens every library is queued; when it closes the run is stopped and the rest
      dropped. The detector saves as it goes, so the next window carries on with the files not
      looked through yet. Checked once a minute, so each may be up to a minute late.
    * `enabled: false` - nothing is queued.
    * `threads:` - how many fingerprints ffmpeg makes at once (default 4).

  A run is a process of its own, monitored but not linked; one that crashes is listed among
  `status/0`'s failures, which are forgotten when the server restarts.
  """
  use GenServer

  import Ecto.Query

  require Logger

  alias Thalia.Media.Library
  alias Thalia.Repo
  alias Thalia.Segments.{Detector, Fingerprint}

  @failures_kept 20
  @check_every_ms :timer.minutes(1)

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "False when `config :thalia, :segments, enabled: false`."
  @spec enabled?() :: boolean()
  def enabled?, do: Keyword.get(Application.get_env(:thalia, :segments, []), :enabled, true)

  @doc "Drops the library from the queue, and stops its run if it's running."
  @spec cancel(integer()) :: :ok
  def cancel(library_id), do: GenServer.call(__MODULE__, {:cancel, library_id})

  @doc "What's running, waiting and failed: the API's `SegmentStatus`."
  @spec status() :: map()
  def status do
    state = GenServer.call(__MODULE__, :state)
    enabled = enabled?()

    %{
      enabled: enabled,
      fingerprints: enabled and Fingerprint.available?(),
      queued: :queue.to_list(state.queue),
      running: state.running && Map.drop(state.running, [:ref, :pid]),
      completed: state.completed,
      failed: state.failed
    }
  end

  # running: nil, or %{ref, pid, library_id, started_at, phase, done, total, current}.
  # failed: newest first. window_opened: when the window the libraries were last queued in
  # opened, so each window queues them once.
  @impl true
  def init(:ok) do
    send(self(), :window_check)

    {:ok, %{queue: :queue.new(), running: nil, completed: 0, failed: [], window_opened: nil}}
  end

  @impl true
  def handle_call({:cancel, library_id}, _from, state) do
    state = %{state | queue: :queue.filter(&(&1 != library_id), state.queue)}

    case state.running do
      %{library_id: ^library_id} -> {:reply, :ok, state |> stop_running() |> run_next()}
      _ -> {:reply, :ok, state}
    end
  end

  def handle_call(:state, _from, state), do: {:reply, state, state}

  @impl true
  def handle_info(:window_check, state) do
    Process.send_after(self(), :window_check, @check_every_ms)

    state =
      if enabled?(),
        do: check_window(state, window_opened_at(NaiveDateTime.local_now(), window())),
        else: state

    {:noreply, state}
  end

  def handle_info({:progress, pid, phase, done, total, current}, %{running: %{pid: pid}} = state) do
    running = %{state.running | phase: phase, done: done, total: total, current: current}
    {:noreply, %{state | running: running}}
  end

  # Progress from a run that's been cancelled
  def handle_info({:progress, _ref, _phase, _done, _total, _current}, state),
    do: {:noreply, state}

  def handle_info({ref, _result}, %{running: %{ref: ref}} = state) do
    # The task also sends a :DOWN message when it exits. We already have the result, so drop it.
    Process.demonitor(ref, [:flush])
    {:noreply, run_next(%{state | running: nil, completed: state.completed + 1})}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, %{running: %{ref: ref}} = state) do
    message = Exception.format_exit(reason)
    library_id = state.running.library_id
    Logger.error("Segment detection for library #{library_id} failed: #{message}")
    failure = %{library_id: library_id, message: message, at: DateTime.utc_now()}
    failed = Enum.take([failure | state.failed], @failures_kept)
    {:noreply, run_next(%{state | running: nil, failed: failed})}
  end

  defp check_window(state, nil) do
    if state.running != nil or not :queue.is_empty(state.queue),
      do: Logger.info("Segment detection window closed: stopping until the next one")

    stop_running(%{state | queue: :queue.new()})
  end

  defp check_window(%{window_opened: opened} = state, opened), do: state

  defp check_window(state, opened) do
    library_ids = Repo.all(from l in Library, order_by: l.id, select: l.id)
    Logger.info("Segment detection window open: queueing #{length(library_ids)} libraries")
    run_next(%{state | queue: :queue.from_list(library_ids), window_opened: opened})
  end

  # When the window `now` is in opened, or nil outside it.
  defp window_opened_at(now, {from, to}) do
    date = NaiveDateTime.to_date(now)
    time = NaiveDateTime.to_time(now)
    after_from = Time.compare(time, from) != :lt
    before_to = Time.compare(time, to) == :lt

    cond do
      Time.compare(from, to) == :lt ->
        if after_from and before_to, do: NaiveDateTime.new!(date, from)

      after_from ->
        NaiveDateTime.new!(date, from)

      before_to ->
        NaiveDateTime.new!(Date.add(date, -1), from)

      true ->
        nil
    end
  end

  defp window do
    case Keyword.fetch!(Application.get_env(:thalia, :segments), :window) do
      {%Time{} = from, %Time{} = to} when from != to ->
        {from, to}

      other ->
        raise ArgumentError,
              "config :thalia, :segments, window: must be {from, to}, two different Times; got #{inspect(other)}"
    end
  end

  defp stop_running(%{running: nil} = state), do: state

  defp stop_running(%{running: %{ref: ref, pid: pid}} = state) do
    Task.Supervisor.terminate_child(Thalia.ScanSupervisor, pid)
    Process.demonitor(ref, [:flush])
    %{state | running: nil}
  end

  defp run_next(%{running: nil} = state) do
    case :queue.out(state.queue) do
      {{:value, library_id}, rest} ->
        parent = self()

        task =
          Task.Supervisor.async_nolink(Thalia.ScanSupervisor, fn ->
            Detector.analyse(library_id, fn phase, done, total, current ->
              send(parent, {:progress, self(), phase, done, total, current})
            end)
          end)

        running = %{
          ref: task.ref,
          pid: task.pid,
          library_id: library_id,
          started_at: DateTime.utc_now(),
          phase: :chapters,
          done: 0,
          total: 0,
          current: nil
        }

        %{state | queue: rest, running: running}

      {:empty, _queue} ->
        state
    end
  end

  defp run_next(state), do: state
end
