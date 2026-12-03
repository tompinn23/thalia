defmodule Thalia.Subtitles do
  @moduledoc """
  Text subtitles as SubRip, ASS or WebVTT files, always UTF-8, and the fonts a file carries for
  its ASS subtitles, cached under `<data_dir>/subtitles`.

  Getting a stream out of a media file means ffmpeg reading the whole file, so the first
  request for any of a file's subtitles extracts all of its text subtitle streams in one pass,
  each in the format that keeps what it has (`lossless_format/1`). Other formats are converted
  from that small file. Subtitle files next to the media are decoded to UTF-8
  (`Thalia.Subtitles.Text`) and converted the same way. Fonts are dumped from the file's
  attachments, in its header, so that's quick.

  Cache entries are named after the source's size and modified time, so a changed file is
  extracted afresh. `Thalia.Subtitles.Jobs` runs one job per entry at a time.
  """

  alias Thalia.FFmpeg
  alias Thalia.Media.{MediaFile, MediaStream, SubtitleFile}
  alias Thalia.Playback.Decider
  alias Thalia.Subtitles.{Complexity, Jobs, Text}

  @type format :: :srt | :ass | :vtt

  # Reading a large remux off a NAS can take this long.
  @extract_timeout :timer.minutes(15)
  @convert_timeout :timer.minutes(1)
  # Callers wait for whatever job is running, which may have started earlier.
  @wait_timeout @extract_timeout + :timer.minutes(1)

  # format => {FFmpeg's codec, its output format, Content-Type}
  @formats %{
    srt: {"subrip", "srt", "application/x-subrip"},
    ass: {"ass", "ass", "text/x-ssa"},
    vtt: {"webvtt", "webvtt", "text/vtt"}
  }

  # Font attachments, by the codec FFmpeg gives them (from their MIME type).
  @fonts %{"ttf" => "font/ttf", "otf" => "font/otf"}

  @doc "`:srt`, `:ass` or `:vtt` from a URL's extension; nil for anything else."
  @spec format_of_extension(String.t()) :: format() | nil
  def format_of_extension(extension),
    do: Enum.find(Map.keys(@formats), &(Atom.to_string(&1) == extension))

  @doc """
  The format a codec is served as, when it's one of them (`subrip`, `ass`, `ssa`, `webvtt`);
  nil for the rest. ASS is SSA v4+: whatever renders SSA renders it.
  """
  @spec format_of_codec(String.t()) :: format() | nil
  def format_of_codec("subrip"), do: :srt
  def format_of_codec(codec) when codec in ["ass", "ssa"], do: :ass
  def format_of_codec("webvtt"), do: :vtt
  def format_of_codec(_codec), do: nil

  @doc "The Content-Type a format is served with, as UTF-8."
  @spec content_type(format()) :: String.t()
  def content_type(format), do: elem(@formats[format], 2) <> "; charset=utf-8"

  # What a text stream is extracted to before any conversion: a format that keeps everything
  # it has. ASS and SSA keep their styling as ASS, WebVTT stays WebVTT, the rest (SubRip,
  # mov_text, MicroDVD ...) become SubRip.
  defp lossless_format(codec) when codec in ["ass", "ssa"], do: :ass
  defp lossless_format("webvtt"), do: :vtt
  defp lossless_format(_codec), do: :srt

  @doc """
  Subtitle stream `stream` of `file` as a `format` file in the cache. `sidecar` is the
  subtitle file the stream is, for an external one (`Thalia.Media.subtitle_source/3`).
  `{:error, :image_subtitle}` for a picture format (PGS, VobSub, DVB), which can only be
  burned into the video.
  """
  @spec subtitle(MediaFile.t(), MediaStream.t(), SubtitleFile.t() | nil, format()) ::
          {:ok, String.t()} | {:error, :image_subtitle | {:failed, String.t()}}
  def subtitle(%MediaFile{} = file, %MediaStream{} = stream, sidecar, format) do
    cond do
      not Decider.text_subtitle?(stream.codec) -> {:error, :image_subtitle}
      sidecar == nil -> embedded(file, stream, format)
      true -> sidecar(sidecar, format)
    end
  end

  @doc """
  How demanding text subtitle stream `stream` is to draw (`Thalia.Subtitles.Complexity`):
  measured from its ASS form for ASS and SSA, extracting it first if need be, so the first
  call for a file can read the whole file. Other text formats are `:plain`.
  """
  @spec complexity(MediaFile.t(), MediaStream.t(), SubtitleFile.t() | nil) ::
          {:ok, Complexity.level()} | {:error, :image_subtitle | {:failed, String.t()}}
  def complexity(%MediaFile{} = file, %MediaStream{codec: codec} = stream, sidecar)
      when codec in ["ass", "ssa"] do
    with {:ok, ass} <- subtitle(file, stream, sidecar, :ass),
         do: {:ok, Complexity.classify(File.read!(ass))}
  end

  def complexity(_file, %MediaStream{codec: codec}, _sidecar) do
    if Decider.text_subtitle?(codec), do: {:ok, :plain}, else: {:error, :image_subtitle}
  end

  @doc """
  What libass needs to paint text subtitle stream `stream` into the video: the track as ASS
  and the folder holding the file's font attachments (nil when it has none), all in the cache.
  """
  @spec burn_files(MediaFile.t(), MediaStream.t(), SubtitleFile.t() | nil) ::
          {:ok, %{ass: String.t(), fonts: String.t() | nil}}
          | {:error, :image_subtitle | :not_found | {:failed, String.t()}}
  def burn_files(%MediaFile{} = file, %MediaStream{} = stream, sidecar) do
    with {:ok, ass} <- subtitle(file, stream, sidecar, :ass),
         {:ok, fonts} <- font_paths(file) do
      {:ok, %{ass: ass, fonts: fonts |> List.first() |> then(&(&1 && Path.dirname(&1)))}}
    end
  end

  defp font_paths(file) do
    file
    |> fonts()
    |> Map.keys()
    |> Enum.sort()
    |> Enum.reduce_while({:ok, []}, fn index, {:ok, paths} ->
      case font(file, index) do
        {:ok, path} -> {:cont, {:ok, [path | paths]}}
        error -> {:halt, error}
      end
    end)
  end

  @doc "The file's font attachments: stream index => Content-Type."
  @spec fonts(MediaFile.t()) :: %{non_neg_integer() => String.t()}
  def fonts(%MediaFile{streams: streams}) do
    for %MediaStream{type: :attachment, codec: codec, stream_index: index} <- streams,
        Map.has_key?(@fonts, codec),
        into: %{},
        do: {index, @fonts[codec]}
  end

  @doc "Font attachment `index` of the file, in the cache. `{:error, :not_found}` for one it doesn't have."
  @spec font(MediaFile.t(), non_neg_integer()) ::
          {:ok, String.t()} | {:error, :not_found | {:failed, String.t()}}
  def font(%MediaFile{} = file, index) do
    fonts = fonts(file)
    dir = Path.join(file_dir(file), "fonts")
    wanted = Path.join(dir, Integer.to_string(index))

    cond do
      not Map.has_key?(fonts, index) ->
        {:error, :not_found}

      File.exists?(wanted) ->
        {:ok, wanted}

      true ->
        in_job(
          dir,
          fn -> ensure(wanted, fn -> dump_fonts(file, Map.keys(fonts), dir) end) end,
          wanted
        )
    end
  end

  ## Streams inside media files

  defp file_dir(file),
    do: cache_dir("f#{file.id}-#{file.size_bytes}-#{DateTime.to_unix(file.mtime)}")

  defp embedded(file, stream, format) do
    dir = file_dir(file)
    lossless = lossless_format(stream.codec)
    extracted = Path.join(dir, "#{stream.stream_index}.#{lossless}")
    wanted = Path.join(dir, "#{stream.stream_index}.#{format}")

    if File.exists?(wanted) do
      {:ok, wanted}
    else
      in_job(
        dir,
        fn ->
          with :ok <- ensure(extracted, fn -> extract_all(file, dir) end) do
            ensure(wanted, fn -> convert(extracted, format, wanted) end)
          end
        end,
        wanted
      )
    end
  end

  # Every text subtitle stream of the file, each as <index>.<format>, in one read of the file.
  defp extract_all(file, dir) do
    outputs =
      for %MediaStream{type: :subtitle, external: false} = s <- file.streams,
          Decider.text_subtitle?(s.codec),
          do: {s.stream_index, lossless_format(s.codec)}

    in_work_dir(dir, "extract", fn work ->
      args =
        ["-i", file.path] ++
          Enum.flat_map(outputs, fn {index, format} ->
            {codec, muxer, _type} = @formats[format]

            [
              "-map",
              "0:#{index}",
              "-c:s",
              codec,
              "-f",
              muxer,
              Path.join(work, "#{index}.#{format}")
            ]
          end)

      ffmpeg(args, @extract_timeout, "extracting the subtitles of #{file.path}")
    end)
  end

  defp dump_fonts(file, indexes, dir) do
    in_work_dir(dir, "dump", fn work ->
      dumps =
        Enum.flat_map(
          indexes,
          &["-dump_attachment:#{&1}", Path.join(work, Integer.to_string(&1))]
        )

      # Nothing to write: the attachments are dumped while the input is opened.
      args = dumps ++ ["-i", file.path, "-t", "0", "-f", "null", "-"]
      ffmpeg(args, @convert_timeout, "extracting the fonts of #{file.path}")
    end)
  end

  ## Subtitle files next to the media

  defp sidecar(sidecar, format) do
    dir =
      cache_dir("s#{hash(sidecar.path)}-#{sidecar.size_bytes}-#{DateTime.to_unix(sidecar.mtime)}")

    utf8 = Path.join(dir, "source" <> String.downcase(Path.extname(sidecar.path)))
    # Served as it is, decoded to UTF-8: but not an .ssa, which ffmpeg rewrites as real ASS.
    as_is = format_of_codec(sidecar.codec) == format and sidecar.codec != "ssa"
    wanted = if as_is, do: utf8, else: Path.join(dir, "sidecar.#{format}")

    if File.exists?(wanted) do
      {:ok, wanted}
    else
      in_job(
        dir,
        fn ->
          with :ok <-
                 ensure(utf8, fn ->
                   write_atomically(utf8, Text.decode(File.read!(sidecar.path)))
                 end) do
            ensure(wanted, fn -> convert(utf8, format, wanted) end)
          end
        end,
        wanted
      )
    end
  end

  ## ffmpeg and the cache

  defp convert(from, format, to) do
    {codec, muxer, _type} = @formats[format]
    tmp = Path.join(Path.dirname(to), ".convert-#{Ecto.UUID.generate()}.#{format}")

    try do
      args = ["-i", from, "-map", "0:0", "-c:s", codec, "-f", muxer, tmp]

      with :ok <- ffmpeg(args, @convert_timeout, "converting #{from} to #{format}") do
        File.rename!(tmp, to)
      end
    after
      File.rm(tmp)
    end
  end

  defp ffmpeg(args, timeout, what) do
    case FFmpeg.run(~w(-nostdin -hide_banner -v error -y) ++ args, timeout, nil, fn _line, acc ->
           acc
         end) do
      {:ok, nil} -> :ok
      {:error, message} -> {:error, {:failed, "#{what} failed: #{message}"}}
    end
  end

  # Runs fun in a fresh directory inside dir, then moves what it wrote into dir: what's in dir
  # is always complete.
  defp in_work_dir(dir, name, fun) do
    work = Path.join(dir, ".#{name}-#{Ecto.UUID.generate()}")
    File.mkdir_p!(work)

    try do
      with :ok <- fun.(work) do
        for file <- File.ls!(work), do: File.rename!(Path.join(work, file), Path.join(dir, file))
        :ok
      end
    after
      File.rm_rf!(work)
    end
  end

  # The job for dir; afterwards wanted should be there.
  defp in_job(dir, job, wanted) do
    File.mkdir_p!(dir)

    case Jobs.run(dir, job, @wait_timeout) do
      :ok ->
        if File.exists?(wanted),
          do: {:ok, wanted},
          else: {:error, {:failed, "ffmpeg didn't write #{wanted}"}}

      {:error, _reason} = error ->
        error
    end
  end

  defp ensure(path, make), do: if(File.exists?(path), do: :ok, else: make.())

  defp write_atomically(path, content) do
    tmp = path <> ".tmp"
    File.write!(tmp, content)
    File.rename!(tmp, path)
  end

  defp cache_dir(name),
    do: Path.join([Application.fetch_env!(:thalia, :data_dir), "subtitles", name])

  defp hash(path),
    do: :crypto.hash(:sha256, path) |> Base.encode16(case: :lower) |> binary_part(0, 16)
end
