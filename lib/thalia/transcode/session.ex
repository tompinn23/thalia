defmodule Thalia.Transcode.Session do
  @moduledoc """
  One device streaming one file over HLS: a process owning the playlists and the ffmpeg run
  writing the segments. Started by `Thalia.Transcode` under `Thalia.Transcode.Sessions`, found
  by id in `Thalia.Transcode.Registry`.

  Every run is cut on the same boundaries, fixed when the session starts
  (`Thalia.Transcode.Segmenting`), so a run can be killed and another started at any segment
  and the segments still fit one playlist. That makes ffmpeg disposable: a run reads ahead of
  the player up to the read-ahead and is stopped there, and is killed and restarted at a seek.

  ffmpeg runs as a port this process owns, so it goes with the session. Its `-progress` lines
  arrive as messages; on each, and when it exits, callers waiting for a segment that is now
  written get their answer. A run is killed by its OS pid and its exit awaited before the next
  starts, so two runs never write the same files.

  A session nobody asks anything of for a minute stops its ffmpeg (a paused player resumes by
  asking again), and is closed after ten.

  A remux cut on keyframes from the container's index (`Thalia.Keyframes`) checks every segment
  ffmpeg cuts, as its own playlist lists them, against the boundaries: the index is the muxer's
  list, and one keyframe it leaves out shifts every segment after it. On a mismatch the index is
  marked bad, ffmpeg is stopped and the keyframes are read from the packets (players asking
  meanwhile wait, then retry). The playlist the player has stays: when each of its segments
  starts on a real keyframe, as it does when the index only left some out, the session cuts on
  the real keyframes from then on. Otherwise it fails, and the next play uses the packets'.
  """
  use GenServer, restart: :temporary

  require Logger

  alias Thalia.FFmpeg
  alias Thalia.Keyframes
  alias Thalia.Media.{FileKeyframes, MediaFile}
  alias Thalia.Playback.Decision
  alias Thalia.Transcode.{Capabilities, Plan, Playlist, Segmenting}

  # A segment no further than this past where the run is gets waited for; further is a seek.
  @wait_ahead_ms 2 * 6 * 1000
  # A run's clock may run this far past what it has written: the segment being made, and the
  # encoder's lag. Its position is held to that, so a stalled video encoder isn't taken for
  # progress.
  @write_lag_ms 2 * 6 * 1000
  @idle_stop_ms :timer.minutes(1)
  @idle_close_ms :timer.minutes(10)
  @idle_check_ms :timer.seconds(10)
  @kept_lines 20
  # A cut's length in ffmpeg's playlist against the boundaries': both are from the same
  # timestamps, so this covers only their rounding to ms.
  @cut_tolerance_ms 2
  # ffmpeg saying the GPU, not the file, is what's failing: it hangs, or the device is lost.
  @gpu_fault ~r/GPU Hang|MFX_ERR_GPU_HANG|MFX_ERR_DEVICE_FAILED|Error during QSV decoding|device lost/i

  @type option ::
          {:id, String.t()}
          | {:owner_id, integer()}
          | {:file, MediaFile.t()}
          | {:decision, Decision.t()}
          | {:burn_text, Plan.burn_text() | nil}
          | {:boundaries, [non_neg_integer()]}
          | {:index_keyframes, FileKeyframes.t() | nil}
          | {:start_ms, non_neg_integer()}
          | {:dir, String.t()}
          | {:capabilities, Capabilities.t()}

  @doc """
  Options: `:id`, `:owner_id`, `:file`, `:decision`, `:burn_text` (the files of a text subtitle
  the decision burns in, else nil), `:boundaries`, `:index_keyframes` (the
  stored keyframes the boundaries came from when read from the container's index, else nil),
  `:start_ms`, `:dir`, `:capabilities`.
  """
  @spec start_link([option()]) :: GenServer.on_start()
  def start_link(opts) do
    id = Keyword.fetch!(opts, :id)
    owner = Keyword.fetch!(opts, :owner_id)

    GenServer.start_link(__MODULE__, opts,
      name: {:via, Registry, {Thalia.Transcode.Registry, id, owner}}
    )
  end

  @doc "The master playlist, naming `index.m3u8` next to it, with `query` after it (see `media_playlist/2`)."
  @spec master_playlist(pid(), String.t()) :: String.t()
  def master_playlist(pid, query), do: GenServer.call(pid, {:master_playlist, query})

  @doc """
  The media playlist: every segment, named `<n>.m4s` or `<n>.ts`, with `query` after each
  URI: "" or `?t=<token>` (see `Thalia.Transcode.Playlist.media/5`).
  """
  @spec media_playlist(pid(), String.t()) :: String.t()
  def media_playlist(pid, query), do: GenServer.call(pid, {:media_playlist, query})

  @doc """
  Playlist segment `n`'s files, once written: one cut segment, or for a remux a run of them
  joined, to be sent one after another (fMP4 fragments and TS packets just concatenate). A
  segment not written yet is waited for up to `timeout`, starting a run there if none is about
  to write it.
  """
  @spec segment(pid(), non_neg_integer(), timeout()) ::
          {:ok, [String.t()]} | {:error, :not_found | :timeout | :closed | {:failed, String.t()}}
  def segment(pid, n, timeout), do: wait_call(pid, {:segment, n}, timeout)

  @doc "The fMP4 initialisation segment, once the first run has written it."
  @spec init_segment(pid(), timeout()) ::
          {:ok, String.t()} | {:error, :not_found | :timeout | :closed | {:failed, String.t()}}
  def init_segment(pid, timeout), do: wait_call(pid, :init_segment, timeout)

  # The server answers when the files are written; the caller gives up after timeout.
  defp wait_call(pid, request, timeout) do
    GenServer.call(pid, request, timeout)
  catch
    :exit, {:timeout, _call} -> {:error, :timeout}
    :exit, {reason, _call} when reason in [:noproc, :normal, :shutdown] -> {:error, :closed}
  end

  ## Server

  @impl true
  def init(opts) do
    # So terminate/2 runs on shutdown, killing ffmpeg and deleting the segments.
    Process.flag(:trap_exit, true)
    file = Keyword.fetch!(opts, :file)
    decision = Keyword.fetch!(opts, :decision)
    boundaries = Keyword.fetch!(opts, :boundaries)
    copy_video = match?(%{copy: true}, decision.video)

    groups =
      if copy_video,
        do: Segmenting.group_starts(boundaries, Segmenting.min_remux_segment_ms()),
        else: Enum.to_list(0..(length(boundaries) - 1))

    state = %{
      id: Keyword.fetch!(opts, :id),
      file: file,
      decision: decision,
      burn_text: Keyword.fetch!(opts, :burn_text),
      capabilities: Keyword.fetch!(opts, :capabilities),
      # set once the GPU failed to decode this file: every later run decodes in software
      software_decode: false,
      boundaries: List.to_tuple(boundaries),
      index_keyframes: Keyword.fetch!(opts, :index_keyframes),
      groups: groups,
      dir: Keyword.fetch!(opts, :dir),
      start_ms: Keyword.fetch!(opts, :start_ms),
      read_ahead_ms: 2_000 * Plan.burst_seconds(decision.method),
      # the ffmpeg run writing segments, and one being killed (its exit awaited)
      run: nil,
      killing: nil,
      # where to start a run once the one being killed has gone
      pending: nil,
      status: :starting,
      failure: nil,
      # the cut segment the player is at, for the read-ahead
      requested: 0,
      # callers waiting for files: {from, {:segment, n} | :init}
      waiters: [],
      # re-reading the keyframes after the index proved wrong: {:reading, task ref}, then
      # {:read, keyframes} until the killed run has gone
      reread: nil,
      last_access: now(),
      runs: 0,
      tag: "session #{String.slice(Keyword.fetch!(opts, :id), 0, 8)}"
    }

    start = group_start(state, cut_at(state, state.start_ms))

    Logger.info(
      "#{state.tag}: #{decision.method} of #{file.path} from #{seconds(cut_ms(state, start))} s; " <>
        "#{tuple_size(state.boundaries)} segments (#{length(groups)} in the playlist)"
    )

    Process.send_after(self(), :idle_check, @idle_check_ms)
    # Segments ready before the player asks, and init.mp4 for the master playlist.
    {:ok, state |> Map.put(:requested, start) |> start_run(start, "start")}
  end

  @impl true
  def handle_call({:master_playlist, query}, _from, state) do
    plan = plan(state, 0)
    {:reply, Playlist.master(plan, state.file, "index.m3u8" <> query), touch(state)}
  end

  def handle_call({:media_playlist, query}, _from, state) do
    starts = Enum.map(state.groups, &cut_ms(state, &1))

    {:reply,
     Playlist.media(starts, state.file.duration_ms, segments(state), state.start_ms, query),
     touch(state)}
  end

  def handle_call(_request, _from, %{status: :failed} = state),
    do: {:reply, {:error, {:failed, state.failure}}, state}

  def handle_call({:segment, n}, _from, state) when n < 0 or n >= length(state.groups),
    do: {:reply, {:error, :not_found}, state}

  def handle_call(:init_segment, _from, %{decision: %{container: :ts}} = state),
    do: {:reply, {:error, :not_found}, state}

  # The cuts move once the keyframes are read: answered after.
  def handle_call(request, from, %{status: :rereading} = state)
      when request == :init_segment or elem(request, 0) == :segment,
      do: {:noreply, %{touch(state) | waiters: [{from, request} | state.waiters]}}

  def handle_call({:segment, n} = request, from, state) do
    state = touch(state)
    cuts = cuts(state, n)

    case Enum.find(cuts, &(not File.exists?(cut_path(state, &1)))) do
      nil ->
        last = cuts.last

        {:reply, reply(state, request), state |> Map.put(:requested, last) |> resume(last)}

      missing ->
        state = %{state | requested: missing} |> request(missing)
        {:noreply, %{state | waiters: [{from, request} | state.waiters]}}
    end
  end

  def handle_call(:init_segment, from, state) do
    state = touch(state)
    init = Path.join(state.dir, Segmenting.init_segment())

    if init_written?(state) do
      {:reply, {:ok, init}, state}
    else
      state =
        if state.run == nil and state.killing == nil,
          do: start_run(state, state.requested, "init.mp4 asked for, nothing running"),
          else: state

      {:noreply, %{state | waiters: [{from, :init} | state.waiters]}}
    end
  end

  @impl true
  def handle_info({port, {:data, {_eol, line}}}, %{run: %{port: port} = run} = state) do
    line = String.trim_trailing(line, "\r")

    state =
      cond do
        String.starts_with?(line, "out_time_us=") ->
          case Integer.parse(String.trim_leading(line, "out_time_us=")) do
            {us, ""} when us >= 0 ->
              %{state | run: %{run | clock_ms: run.seek_ms + div(us, 1000)}}

            _not_yet ->
              state
          end

        String.starts_with?(line, "progress=") ->
          state |> progressed(line == "progress=end") |> check_cuts() |> answer_waiters()

        FFmpeg.progress_line?(line) ->
          state

        line =~ @gpu_fault ->
          Logger.warning("#{run.tag}: ffmpeg reports a GPU fault: #{line}")
          gpu_fault(state)

        true ->
          Logger.debug("#{run.tag}: #{line}")
          %{state | run: %{run | lines: Enum.take([line | run.lines], @kept_lines)}}
      end

    {:noreply, state}
  end

  def handle_info({port, {:exit_status, status}}, %{run: %{port: port} = run} = state) do
    state = %{state | run: nil}

    lines = run.lines |> Enum.reverse() |> Enum.join("\n")

    state =
      cond do
        status == 0 ->
          Logger.info("#{run.tag}: finished, to #{seconds(run.clock_ms)} s")
          # wrote its range to the end of the file
          %{state | status: :stopped}

        # An unprobed profile, a GPU at its session limit, a driver hiccup: software can
        # still do it.
        not state.software_decode and Plan.decodes_on_gpu?(plan(state, run.start)) ->
          Logger.warning(
            "#{run.tag}: ffmpeg exited with #{status} decoding on the GPU; retrying in software:\n#{lines}"
          )

          start_run(
            %{state | software_decode: true},
            run.start,
            "software decode after the GPU run failed"
          )

        true ->
          fail(
            state,
            "ffmpeg exited with #{status}" <> if(lines == "", do: "", else: ":\n#{lines}")
          )
      end

    {:noreply, answer_waiters(state)}
  end

  # The killed run has gone: start the next, if one is wanted.
  def handle_info(
        {port, {:exit_status, _status}},
        %{killing: %{port: port}, pending: pending} = state
      ) do
    state = %{state | killing: nil, pending: nil} |> rebase_when_stopped()
    state = if pending, do: start_run(state, pending, "after a seek"), else: state
    {:noreply, answer_waiters(state)}
  end

  # The keyframes, read from the packets after the index proved wrong.
  def handle_info({ref, result}, %{reread: {:reading, ref}} = state) do
    Process.demonitor(ref, [:flush])

    state =
      case result do
        {:ok, %FileKeyframes{keyframes_ms: keyframes}} ->
          rebase_when_stopped(%{state | reread: {:read, keyframes}})

        {:error, reason} ->
          fail(
            %{state | reread: nil},
            "Reading the keyframes of #{state.file.path} from its packets failed: #{inspect(reason)}"
          )
      end

    {:noreply, answer_waiters(state)}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, %{reread: {:reading, ref}} = state) do
    state =
      fail(
        %{state | reread: nil},
        "Reading the keyframes of #{state.file.path} from its packets crashed: #{inspect(reason)}"
      )

    {:noreply, answer_waiters(state)}
  end

  # The keyframe reader's exit (trap_exit); a crash comes as :DOWN as well.
  def handle_info({:EXIT, pid, _reason}, state) when is_pid(pid), do: {:noreply, state}

  # A killed run's lines, still in the mailbox after it was replaced.
  def handle_info({port, {:data, _line}}, state) when is_port(port), do: {:noreply, state}
  def handle_info({:EXIT, port, _reason}, state) when is_port(port), do: {:noreply, state}

  def handle_info(:idle_check, state) do
    idle = now() - state.last_access

    cond do
      idle > @idle_close_ms ->
        Logger.info("#{state.tag}: closing after #{div(idle, 1000)} s idle")
        {:stop, :normal, state}

      idle > @idle_stop_ms and state.run != nil ->
        Process.send_after(self(), :idle_check, @idle_check_ms)
        {:noreply, state |> kill("player idle") |> Map.put(:status, :stopped)}

      true ->
        Process.send_after(self(), :idle_check, @idle_check_ms)
        {:noreply, state}
    end
  end

  @impl true
  def terminate(_reason, state) do
    for {from, _request} <- state.waiters, do: GenServer.reply(from, {:error, :closed})
    if state.run, do: kill_os_process(state.run.os_pid)
    if state.killing, do: kill_os_process(state.killing.os_pid)
    File.rm_rf!(state.dir)
    Logger.info("#{state.tag}: closed after #{state.runs} run(s)")
  end

  ## Runs

  # What to do for a request of cut segment n that isn't written: wait for the run that is
  # about to write it, else start one there.
  defp request(state, n) do
    case state.run do
      %{start: start} = run when n >= start ->
        if cut_ms(state, n) - position(state, run) <= @wait_ahead_ms,
          do: state,
          else: restart(state, n, "seek to segment #{n}")

      _none_or_after ->
        restart(state, n, "segment #{n} asked for")
    end
  end

  # With no run, start one at the first missing segment after n once the player is within half
  # the read-ahead of it. Half, not all: a run stopped at the full read-ahead would otherwise be
  # restarted at the very next request, and stopped again a segment later.
  defp resume(%{run: nil, killing: nil, status: status} = state, n)
       when status not in [:failed, :rereading] do
    last = tuple_size(state.boundaries)
    missing = Enum.find((n + 1)..(last - 1)//1, &(not File.exists?(cut_path(state, &1))))

    if missing && cut_ms(state, missing) - cut_ms(state, n) <= div(state.read_ahead_ms, 2),
      do: start_run(state, missing, "player at segment #{n}"),
      else: state
  end

  defp resume(state, _n), do: state

  defp restart(state, n, why) do
    case state do
      %{run: nil, killing: nil} -> start_run(state, n, why)
      %{run: nil} -> %{state | pending: n}
      _running -> state |> kill(why) |> Map.put(:pending, n)
    end
  end

  # A playlist segment of several joined cut segments must come from one run: a second run's
  # audio doesn't continue the first's, so a run starts where its playlist segment does.
  defp start_run(state, wanted, why) do
    start = group_start(state, wanted)
    plan = plan(state, start)
    File.mkdir_p!(state.dir)
    port = FFmpeg.open(Plan.args(plan))
    {:os_pid, os_pid} = Port.info(port, :os_pid)
    number = state.runs + 1
    tag = "#{state.tag} run #{number}"

    Logger.info(
      "#{tag}: started at segment #{start} (#{seconds(plan.seek_ms)} s): #{why}; " <>
        Plan.describe(plan)
    )

    Logger.debug(fn -> "#{tag}: ffmpeg #{Enum.join(Plan.args(plan), " ")}" end)

    run = %{
      port: port,
      os_pid: os_pid,
      start: start,
      seek_ms: plan.seek_ms,
      clock_ms: plan.seek_ms,
      next_unwritten: start,
      lines: [],
      tag: tag
    }

    %{state | run: run, status: :starting, runs: number}
  end

  # Kills the run; its exit, awaited in handle_info, lets the next one start.
  defp kill(%{run: nil} = state, _why), do: state

  defp kill(%{run: run} = state, why) do
    Logger.info("#{run.tag}: stopped (#{why}) at #{seconds(run.clock_ms)} s")
    kill_os_process(run.os_pid)
    %{state | run: nil, killing: Map.take(run, [:port, :os_pid])}
  end

  defp kill_os_process(os_pid) do
    {output, status} =
      case :os.type() do
        {:win32, _} ->
          System.cmd("taskkill", ["/F", "/PID", Integer.to_string(os_pid)],
            stderr_to_stdout: true
          )

        {:unix, _} ->
          System.cmd("kill", ["-KILL", Integer.to_string(os_pid)], stderr_to_stdout: true)
      end

    # Fails when it exited by itself meanwhile; its exit message still comes.
    if status != 0, do: Logger.debug("Killing ffmpeg #{os_pid}: #{String.trim(output)}")
  end

  defp progressed(%{run: run} = state, ended) do
    at = position(state, run)
    ahead = at - cut_ms(state, state.requested)
    state = %{state | run: %{run | next_unwritten: next_unwritten(state, run)}, status: :running}

    if not ended and ahead > state.read_ahead_ms,
      do: state |> kill("read-ahead: #{seconds(ahead)} s ahead") |> Map.put(:status, :stopped),
      else: state
  end

  # How far into the file a run has got: its clock, held to just past the last segment it has
  # written; and at least everything before the first one it hasn't written.
  defp position(state, run) do
    next = next_unwritten(state, run)

    if next >= tuple_size(state.boundaries),
      do: run.clock_ms,
      else: max(min(run.clock_ms, cut_ms(state, next) + @write_lag_ms), cut_ms(state, next))
  end

  defp next_unwritten(state, run) do
    last = tuple_size(state.boundaries)
    Enum.find(run.next_unwritten..(last - 1)//1, last, &(not File.exists?(cut_path(state, &1))))
  end

  defp fail(state, why) do
    Logger.warning("#{state.tag} failed: #{why}")
    %{kill(state, "session failed") | status: :failed, failure: why}
  end

  # Re-reads the keyframes when ffmpeg cut a segment where the index's don't say: see the
  # moduledoc. A run's first cut starts where its seek landed, which isn't the index's doing,
  # and the file's last runs to its end, so neither is checked.
  defp check_cuts(%{index_keyframes: nil} = state), do: state

  defp check_cuts(state) do
    case File.read(Path.join(state.dir, Segmenting.ffmpeg_playlist())) do
      {:ok, playlist} ->
        last = tuple_size(state.boundaries) - 1

        playlist
        |> ffmpeg_cuts()
        |> Enum.drop(1)
        |> Enum.find_value(fn {n, ms} -> cut_mismatch(state, n, ms, last) end)
        |> case do
          nil ->
            state

          why ->
            reread(state, why)
        end

      {:error, :enoent} ->
        state
    end
  end

  defp cut_mismatch(_state, n, _ms, last) when n > last,
    do: "ffmpeg cut segment #{n}, past the index's #{last + 1} keyframes"

  defp cut_mismatch(_state, last, _ms, last), do: nil

  defp cut_mismatch(state, n, ms, _last) do
    expected = cut_ms(state, n + 1) - cut_ms(state, n)

    if abs(ms - expected) > @cut_tolerance_ms,
      do: "ffmpeg cut segment #{n} #{ms} ms long, where the index says #{expected} ms"
  end

  defp reread(state, why) do
    :ok = Keyframes.distrust(state.index_keyframes)
    %{file: file, decision: %{video: %{stream_index: index}}} = state

    Logger.warning(
      "#{state.tag}: the keyframes in #{file.path}'s index don't match its video: #{why}. " <>
        "Reading them from its packets"
    )

    task = Task.async(fn -> Keyframes.fetch(file, index) end)

    %{
      kill(state, "index keyframes wrong")
      | status: :rereading,
        index_keyframes: nil,
        pending: nil,
        reread: {:reading, task.ref}
    }
  end

  # Cuts on the keyframes read, once the killed run has gone (it could still write a segment
  # under the old numbering). Every playlist segment must start on one of them: the player
  # has the playlist, so its segments' times can't move.
  defp rebase_when_stopped(%{reread: {:read, keyframes}, killing: nil} = state) do
    boundaries =
      Enum.filter(Segmenting.keyframe_boundaries(keyframes), &(&1 < state.file.duration_ms))

    starts = Enum.map(state.groups, &cut_ms(state, &1))
    at = cut_ms(state, state.requested)
    state = %{state | reread: nil}

    case match_starts(starts, boundaries, 0, []) do
      {:ok, groups} ->
        File.rm_rf!(state.dir)
        state = %{state | boundaries: List.to_tuple(boundaries), groups: groups, status: :stopped}
        requested = cut_at(state, at)

        Logger.info(
          "#{state.tag}: #{length(keyframes)} keyframes read from the packets, " <>
            "#{tuple_size(state.boundaries)} segments; the playlist stays"
        )

        start_run(%{state | requested: requested}, requested, "keyframes read from the packets")

      {:error, ms} ->
        fail(
          state,
          "The keyframes in #{state.file.path}'s index don't match its video, and the " <>
            "playlist has a segment at #{seconds(ms)} s, where the video has no keyframe. " <>
            "Play it again: its keyframes are now read from the packets."
        )
    end
  end

  defp rebase_when_stopped(state), do: state

  # Each playlist segment's start (ascending) as an index into the boundaries (ascending), to
  # within the rounding of either to ms; else the first start without a keyframe.
  defp match_starts([], _boundaries, _i, acc), do: {:ok, Enum.reverse(acc)}
  defp match_starts([ms | _starts], [], _i, _acc), do: {:error, ms}

  defp match_starts([ms | rest] = starts, [boundary | boundaries], i, acc) do
    cond do
      abs(boundary - ms) <= @cut_tolerance_ms -> match_starts(rest, boundaries, i + 1, [i | acc])
      boundary < ms -> match_starts(starts, boundaries, i + 1, acc)
      true -> {:error, ms}
    end
  end

  # The cut segments ffmpeg's own playlist lists, in order: {n, length in ms}.
  defp ffmpeg_cuts(playlist) do
    ~r/^#EXTINF:([0-9.]+),\s*\n([^#\s][^\r\n]*)/m
    |> Regex.scan(playlist, capture: :all_but_first)
    |> Enum.map(fn [seconds, uri] ->
      {seconds, ""} = Float.parse(seconds)
      {n, _extension} = uri |> Path.basename() |> Integer.parse()
      {n, round(seconds * 1000)}
    end)
  end

  # Answers every caller whose files are written; on failure, all of them.
  defp answer_waiters(%{status: :failed} = state) do
    for {from, _request} <- state.waiters,
        do: GenServer.reply(from, {:error, {:failed, state.failure}})

    %{state | waiters: []}
  end

  # Nothing is ready while the cuts are about to move.
  defp answer_waiters(%{status: :rereading} = state), do: state

  defp answer_waiters(state) do
    # A caller that gave up (its call timed out) has nothing more to wait for.
    live = Enum.filter(state.waiters, fn {{pid, _tag}, _request} -> Process.alive?(pid) end)

    {ready, waiting} =
      Enum.split_with(live, fn
        {_from, :init} -> init_written?(state)
        {_from, {:segment, n}} -> Enum.all?(cuts(state, n), &File.exists?(cut_path(state, &1)))
      end)

    for {from, request} <- ready, do: GenServer.reply(from, reply(state, request))
    %{state | waiters: waiting}
  end

  defp reply(state, :init), do: {:ok, Path.join(state.dir, Segmenting.init_segment())}
  defp reply(state, {:segment, n}), do: {:ok, Enum.map(cuts(state, n), &cut_path(state, &1))}

  # The cut segments playlist segment n joins.
  defp cuts(state, n) do
    from_cut = Enum.at(state.groups, n)
    to_cut = Enum.at(state.groups, n + 1, tuple_size(state.boundaries))
    from_cut..(to_cut - 1)//1
  end

  # ffmpeg writes init.mp4 in place (temp_file only covers media segments), so it exists, empty,
  # well before it's complete: it is once it has bytes and a media segment exists, since ffmpeg
  # finishes it before the first segment.
  defp init_written?(state) do
    case File.stat(Path.join(state.dir, Segmenting.init_segment())) do
      {:ok, %File.Stat{size: size}} when size > 0 ->
        state.dir |> File.ls!() |> Enum.any?(&String.ends_with?(&1, Segmenting.extension(:fmp4)))

      _not_yet ->
        false
    end
  end

  ## Helpers

  defp plan(state, start) do
    plan =
      Plan.new(
        state.file,
        state.decision,
        state.burn_text,
        Tuple.to_list(state.boundaries),
        start,
        state.dir,
        state.capabilities
      )

    if state.software_decode, do: Plan.with_software_decode(plan), else: plan
  end

  # ffmpeg doesn't exit when the GPU fails: it retries every packet and writes nothing, so
  # waiting for it to fail never comes. Decode in software from the first segment not written.
  defp gpu_fault(%{run: run} = state) do
    if state.software_decode or not Plan.decodes_on_gpu?(plan(state, run.start)) do
      state
    else
      %{state | software_decode: true}
      |> restart(next_unwritten(state, run), "software decode after the GPU faulted")
    end
  end

  defp segments(state), do: state.decision.container
  defp cut_ms(state, n), do: elem(state.boundaries, n)
  defp cut_path(state, n), do: Path.join(state.dir, Segmenting.segment_name(n, segments(state)))

  # The cut segment holding this position.
  defp cut_at(state, ms) do
    state.boundaries
    |> Tuple.to_list()
    |> Enum.take_while(&(&1 <= ms))
    |> length()
    |> max(1)
    |> Kernel.-(1)
  end

  # The cut segment the playlist segment holding cut n starts at.
  defp group_start(state, n), do: state.groups |> Enum.take_while(&(&1 <= n)) |> List.last()

  defp touch(state), do: %{state | last_access: now()}
  defp now, do: System.monotonic_time(:millisecond)
  defp seconds(ms), do: :erlang.float_to_binary(ms / 1000, decimals: 1)
end
