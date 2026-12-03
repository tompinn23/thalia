defmodule Thalia.FFmpeg do
  @moduledoc """
  Runs the ffmpeg command-line tool, for the work that may: trickplay thumbnails, intro and
  credits detection, transcoding (`Thalia.Transcode`) and subtitles (`Thalia.Subtitles`).
  Everything else uses FFmpeg's libraries (`Thalia.Probe`).

  `config :thalia, :ffmpeg` is its path: the static build `native/ffmpeg/cli/fetch-cli.sh`
  downloads (it has chromaprint, which intro and credits detection needs). On Unix it runs under `nice`
  (`config :thalia, :ffmpeg_nice`, 1 to 19, 0 for normal priority); on Windows at normal priority.

  A run that is cut short (a timeout, or its caller exits) closes ffmpeg's pipes: ffmpeg stops
  the next time it writes to them, so give it `-progress pipe:1` to make sure it does.
  """

  # Lines ffmpeg's -progress writes, as opposed to its messages
  @progress ~r/^[a-z_0-9]+=/
  @kept_lines 20

  @doc """
  Runs ffmpeg with `args` (without the program), folding each line it writes to stdout or
  stderr into `acc` with `on_line`. `{:error, message}` when it exits with an error or takes
  longer than `timeout_ms`; the message has its last lines that aren't `-progress` output.
  """
  @spec run([String.t()], pos_integer(), acc, (String.t(), acc -> acc)) ::
          {:ok, acc} | {:error, String.t()}
        when acc: term()
  def run(args, timeout_ms, acc, on_line) do
    port = open(args)
    deadline = System.monotonic_time(:millisecond) + timeout_ms
    collect(port, {deadline, timeout_ms}, on_line, {"", [], acc})
  end

  @doc """
  Starts ffmpeg with `args` (without the program) as a port owned by the caller, which gets
  its output as `{port, {:data, {:eol | :noeol, line}}}` (stdout and stderr together) and
  `{port, {:exit_status, status}}` when it exits.
  """
  @spec open([String.t()]) :: port()
  def open(args) do
    {program, args} = command(args)

    Port.open({:spawn_executable, program}, [
      :binary,
      :exit_status,
      :stderr_to_stdout,
      :hide,
      {:line, 8192},
      args: args
    ])
  end

  @doc "Whether a line ffmpeg wrote is `-progress` output (`key=value`), not a message."
  @spec progress_line?(String.t()) :: boolean()
  def progress_line?(line), do: line =~ @progress

  @doc """
  ffmpeg's absolute path. The first time in this VM it's checked to be the build its
  `ffmpeg-cli.properties` (beside it) describes, by sha256, so nothing runs a different ffmpeg
  than the one pinned. Raises when it isn't there, or isn't that build.
  """
  @spec executable() :: String.t()
  def executable do
    path = Application.fetch_env!(:thalia, :ffmpeg)

    case :persistent_term.get({__MODULE__, :verified}, nil) do
      ^path ->
        path

      _not_yet ->
        verify!(path)
        :persistent_term.put({__MODULE__, :verified}, path)
        path
    end
  end

  @fetch "run native/ffmpeg/cli/fetch-cli.sh <platform>"

  @doc "The pinned build's ffmpeg version (`ffmpeg.version=` in its `ffmpeg-cli.properties`)."
  @spec version() :: String.t()
  def version do
    properties = Path.join(Path.dirname(executable()), "ffmpeg-cli.properties")

    case Regex.run(~r/^ffmpeg\.version=(\S+)\s*$/m, File.read!(properties),
           capture: :all_but_first
         ) do
      [version] -> version
      nil -> raise "#{properties} has no ffmpeg.version= line: #{@fetch}"
    end
  end

  defp verify!(path) do
    if !File.regular?(path),
      do: raise("ffmpeg (config :thalia, :ffmpeg) is not at #{path}: #{@fetch}")

    properties = Path.join(Path.dirname(path), "ffmpeg-cli.properties")

    expected =
      case File.read(properties) do
        {:ok, text} ->
          case Regex.run(~r/^sha256=([0-9a-f]{64})\s*$/m, text, capture: :all_but_first) do
            [sha256] -> sha256
            nil -> raise "#{properties} has no sha256= line for ffmpeg: #{@fetch}"
          end

        {:error, reason} ->
          raise "#{path} has no #{Path.basename(properties)} beside it (#{:file.format_error(reason)}), " <>
                  "so it isn't the pinned build: #{@fetch}"
      end

    actual =
      path
      |> File.stream!(2_097_152)
      |> Enum.reduce(:crypto.hash_init(:sha256), &:crypto.hash_update(&2, &1))
      |> :crypto.hash_final()
      |> Base.encode16(case: :lower)

    if actual != expected,
      do:
        raise(
          "#{path} isn't the build #{Path.basename(properties)} describes " <>
            "(sha256 #{actual}, expected #{expected}): #{@fetch}"
        )
  end

  defp command(args) do
    ffmpeg = executable()
    nice = Application.get_env(:thalia, :ffmpeg_nice, 10)

    case {:os.type(), nice} do
      {{:unix, _}, n} when n in 1..19 ->
        nice_program =
          System.find_executable("nice") || raise "nice was not found on the PATH"

        {nice_program, ["-n", Integer.to_string(n), ffmpeg | args]}

      _ ->
        {ffmpeg, args}
    end
  end

  # partial: a line longer than the port's buffer, so far. kept: the last messages, newest first.
  defp collect(port, {deadline, timeout_ms} = limit, on_line, {partial, kept, acc}) do
    remaining = max(deadline - System.monotonic_time(:millisecond), 0)

    receive do
      {^port, {:data, {:noeol, part}}} ->
        collect(port, limit, on_line, {partial <> part, kept, acc})

      {^port, {:data, {:eol, part}}} ->
        line = String.trim_trailing(partial <> part, "\r")
        kept = if line =~ @progress, do: kept, else: Enum.take([line | kept], @kept_lines)
        collect(port, limit, on_line, {"", kept, on_line.(line, acc)})

      {^port, {:exit_status, 0}} ->
        {:ok, acc}

      {^port, {:exit_status, status}} ->
        {:error,
         "ffmpeg exited with status #{status}: #{kept |> Enum.reverse() |> Enum.join("\n")}"}
    after
      remaining ->
        Port.close(port)
        {:error, "ffmpeg did not finish within #{div(timeout_ms, 1000)}s"}
    end
  end
end
