defmodule Thalia.Trickplay do
  @moduledoc """
  Trickplay: the small preview frames a player shows while the viewer drags the scrub bar. One
  frame is taken every interval, scaled to a fixed width and packed into JPEG sprite sheets of
  columns x rows frames, row by row, as Jellyfin lays them out. They're kept under
  `<data_dir>/trickplay`.

  `generate/2` runs ffmpeg once over the whole file (`Thalia.FFmpeg`) and packs the frames into
  sheets with libvips (`Thalia.ImageResizer.NIF.sheet/4`). It's for `Thalia.Trickplay.Queue`'s
  workers, never requests: those only read what's made. A file's folder is named after its size
  and mtime and the settings, so a changed file or a changed setting is made afresh. A `.done`
  marker, holding how many frames there are, is written last: a folder without one is a failed
  or interrupted run, and is redone.

  The settings, read again for every file (`config :thalia, :trickplay`):

    * `:width` - each frame's width in pixels, at least 16 (rounded down to even)
    * `:interval_seconds` - video time between frames, at least 1
    * `:columns`, `:rows` - frames per sheet
    * `:keyframes_only` - decode only keyframes: far faster, but each frame is the keyframe
      nearest its time, so with keyframes far apart some repeat
  """

  alias Thalia.FFmpeg
  alias Thalia.ImageResizer.NIF
  alias Thalia.Media.{MediaFile, MediaStream}

  @done ".done"
  @timeout_ms :timer.minutes(60)

  @typedoc """
  Where each frame is: frame `n` (from 0, at `n * interval_ms`) is in sheet
  `div(n, columns * rows)`, at column `rem(n, columns)` and row `rem(div(n, columns), rows)`.
  """
  @type layout :: %{
          width: pos_integer(),
          height: pos_integer(),
          columns: pos_integer(),
          rows: pos_integer(),
          interval_ms: pos_integer(),
          thumbnail_count: pos_integer()
        }

  @typedoc "Why a file can't have trickplay, or why making it failed."
  @type error :: {:unavailable, String.t()} | {:failed, String.t()}

  @doc "How the file's sheets are laid out; runs no ffmpeg."
  @spec layout(MediaFile.t()) :: {:ok, layout()} | {:error, {:unavailable, String.t()}}
  def layout(%MediaFile{} = file) do
    with {:ok, video} <- video(file), do: layout(file, video, params())
  end

  @doc """
  The layout of the file's sheets as made: as `layout/1`, but with the frames ffmpeg made, which
  can be fewer than the container's duration promised. `{:error, :not_found}` until they're made.
  """
  @spec made_layout(MediaFile.t()) ::
          {:ok, layout()} | {:error, :not_found | {:unavailable, String.t()}}
  def made_layout(%MediaFile{} = file) do
    params = params()

    with {:ok, video} <- video(file),
         {:ok, layout} <- layout(file, video, params) do
      case File.read(Path.join(dir(file, params), @done)) do
        {:ok, count} -> {:ok, %{layout | thumbnail_count: String.to_integer(count)}}
        {:error, :enoent} -> {:error, :not_found}
      end
    end
  end

  @doc "How many sheets a layout has."
  @spec sheets(layout()) :: pos_integer()
  def sheets(%{columns: columns, rows: rows, thumbnail_count: count}),
    do: div(count + columns * rows - 1, columns * rows)

  @doc "Whether the file's sheets are made, for its current size and mtime and the settings."
  @spec ready?(MediaFile.t()) :: boolean()
  def ready?(%MediaFile{} = file), do: File.exists?(Path.join(dir(file, params()), @done))

  @doc """
  Sheet `n` (from 0) in the cache. nil when the sheets aren't made, or the video ran out
  before this sheet.
  """
  @spec sheet(MediaFile.t(), non_neg_integer()) :: Path.t() | nil
  def sheet(%MediaFile{} = file, n) do
    dir = dir(file, params())
    sheet = Path.join(dir, "#{n}.jpg")
    if File.exists?(Path.join(dir, @done)) and File.regular?(sheet), do: sheet
  end

  @doc """
  Makes all the file's sheets, with one ffmpeg run over it; returns at once if they're made.
  Takes as long as the file takes to read. `progress` is called with how many of the file's
  frames are made, and how many there will be, as they are.
  """
  @spec generate(MediaFile.t(), (non_neg_integer(), pos_integer() -> any())) ::
          :ok | {:error, error()}
  def generate(%MediaFile{} = file, progress) do
    params = params()

    with {:ok, video} <- video(file),
         {:ok, layout} <- layout(file, video, params) do
      dir = dir(file, params)

      if File.exists?(Path.join(dir, @done)),
        do: :ok,
        else: make(file, video, layout, params, dir, progress)
    end
  end

  defp make(file, video, layout, params, dir, progress) do
    cache = Path.dirname(dir)
    work = Path.join(cache, ".work-#{System.unique_integer([:positive])}")
    File.mkdir_p!(work)
    total = layout.thumbnail_count
    progress.(0, total)

    try do
      on_line = fn
        "frame=" <> frames, nil ->
          case Integer.parse(frames) do
            {done, _} -> progress.(min(done, total), total)
            :error -> :ok
          end

          nil

        _line, nil ->
          nil
      end

      with :ok <- run(file, video, layout, params, work, on_line),
           {:ok, count} <- stitch(file, work, layout) do
        progress.(total, total)
        # Every sheet first, then the marker: a crash between leaves no marker, and it's redone.
        File.rm_rf!(dir)
        File.mkdir_p!(dir)

        for name <- File.ls!(work), name =~ ~r/^\d+\.jpg$/ do
          File.rename!(Path.join(work, name), Path.join(dir, name))
        end

        File.write!(Path.join(dir, @done), Integer.to_string(count))
      end
    after
      File.rm_rf(work)
    end
  end

  # fps takes one frame per interval. scale to a computed height (not -2), so it matches the
  # layout players are told. One file per frame rather than ffmpeg's tile filter, whose
  # progress only moves once a whole sheet is done.
  defp run(file, video, layout, params, work, on_line) do
    filter =
      "fps=1000/#{layout.interval_ms},scale=#{layout.width}:#{layout.height}:flags=bicubic,setsar=1"

    args =
      ["-nostdin", "-hide_banner", "-v", "error", "-y"] ++
        if(params.keyframes_only, do: ["-skip_frame", "nokey"], else: []) ++
        ["-i", file.path, "-map", "0:#{video.stream_index}", "-an", "-sn", "-dn"] ++
        ["-vf", filter, "-fps_mode", "passthrough", "-q:v", "2", "-f", "image2"] ++
        ["-start_number", "0", "-progress", "pipe:1", "-nostats", Path.join(work, "t%d.jpg")]

    case FFmpeg.run(args, @timeout_ms, nil, on_line) do
      {:ok, nil} -> :ok
      {:error, message} -> {:error, {:failed, message}}
    end
  end

  # Packs t0.jpg, t1.jpg ... into 0.jpg, 1.jpg ..., columns x rows frames each, and returns how
  # many frames there were. The duration is the container's: the video can be shorter, and
  # keyframes-only decoding can lose the last frame, so there may be fewer than the layout says.
  defp stitch(file, work, layout) do
    frames =
      Stream.iterate(0, &(&1 + 1))
      |> Stream.map(&Path.join(work, "t#{&1}.jpg"))
      |> Enum.take_while(&File.regular?/1)

    if frames == [] do
      {:error, {:failed, "ffmpeg made no frames from #{file.path}"}}
    else
      frames
      |> Enum.chunk_every(layout.columns * layout.rows)
      |> Enum.with_index()
      |> Enum.reduce_while({:ok, length(frames)}, fn {chunk, n}, ok ->
        case NIF.sheet(chunk, Path.join(work, "#{n}.jpg"), layout.columns, layout.rows) do
          :ok -> {:cont, ok}
          {:error, message} -> {:halt, {:error, {:failed, "libvips: #{message}"}}}
        end
      end)
    end
  end

  # The first real video stream: not the cover art some files carry as one.
  defp video(%MediaFile{streams: streams}) do
    case Enum.find(streams, &match?(%MediaStream{type: :video, attached_pic: false}, &1)) do
      nil -> {:error, {:unavailable, "the file has no video"}}
      video -> {:ok, video}
    end
  end

  defp layout(%MediaFile{duration_ms: duration}, %MediaStream{} = video, params) do
    cond do
      not (is_integer(duration) and duration > 0) ->
        {:error, {:unavailable, "the file has no known duration"}}

      not (is_integer(video.width) and is_integer(video.height)) ->
        {:error, {:unavailable, "the video's size is unknown"}}

      true ->
        height = max(2, round(params.width * video.height / video.width / 2) * 2)
        count = div(duration + params.interval_ms - 1, params.interval_ms)

        {:ok,
         %{
           width: params.width,
           height: height,
           columns: params.columns,
           rows: params.rows,
           interval_ms: params.interval_ms,
           thumbnail_count: max(1, count)
         }}
    end
  end

  defp dir(%MediaFile{} = file, params) do
    name =
      "f#{file.id}-#{file.size_bytes}-#{DateTime.to_unix(file.mtime)}" <>
        "-#{params.width}-#{params.interval_ms}-#{params.columns}x#{params.rows}"

    Path.join([Application.fetch_env!(:thalia, :data_dir), "trickplay", name])
  end

  defp params do
    config = Application.get_env(:thalia, :trickplay, [])
    width = Keyword.get(config, :width, 320)
    interval_ms = Keyword.get(config, :interval_seconds, 10) * 1000
    columns = Keyword.get(config, :columns, 10)
    rows = Keyword.get(config, :rows, 10)

    unless width >= 16 and interval_ms >= 1000 and columns >= 1 and rows >= 1 do
      raise ArgumentError,
            "config :thalia, :trickplay needs width >= 16, interval_seconds >= 1 and " <>
              "columns and rows >= 1, got #{inspect(config)}"
    end

    # yuv420 wants even sizes
    %{
      width: width - rem(width, 2),
      interval_ms: interval_ms,
      columns: columns,
      rows: rows,
      keyframes_only: Keyword.get(config, :keyframes_only, true)
    }
  end
end
