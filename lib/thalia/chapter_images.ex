defmodule Thalia.ChapterImages do
  @moduledoc """
  A picture of each of a file's chapters, for a player's chapter menu: one frame a little way
  into the chapter (10 s, or a quarter of a shorter one), scaled to a fixed width, as JPEG. Kept
  under `<data_dir>/chapters`, in a folder named after the file's size and mtime and the width,
  so a changed file or width is made afresh; a `.done` marker is written last.

  `generate/1` runs ffmpeg once per chapter, seeking to the keyframe before its time, so it
  reads little of the file. It's for `Thalia.ChapterImages.Queue`, never requests: those only
  read what's made.

  `config :thalia, :chapter_images`: `enabled:` (default true) and `width:` (default 320, at
  least 16, rounded down to even).
  """

  alias Thalia.FFmpeg
  alias Thalia.Media.{Chapter, MediaFile, MediaStream}

  @done ".done"
  @into_chapter_ms 10_000
  @timeout_ms :timer.minutes(2)

  @doc "Whether chapter pictures are made at all."
  @spec enabled?() :: boolean()
  def enabled?, do: Keyword.get(config(), :enabled, true)

  @doc "The width pictures are made at."
  @spec width() :: pos_integer()
  def width do
    width = Keyword.get(config(), :width, 320)

    unless is_integer(width) and width >= 16 do
      raise ArgumentError,
            "config :thalia, :chapter_images needs a width of at least 16, got #{inspect(width)}"
    end

    width - rem(width, 2)
  end

  @doc "The file's chapters in order, each with its index: what the API numbers them by."
  @spec chapters(MediaFile.t()) :: [{non_neg_integer(), Chapter.t()}]
  def chapters(%MediaFile{chapters: chapters}),
    do: chapters |> Enum.sort_by(& &1.start_ms) |> Enum.with_index(fn c, i -> {i, c} end)

  @doc "Whether the file's pictures are made, for its current size and mtime and the width."
  @spec ready?(MediaFile.t()) :: boolean()
  def ready?(%MediaFile{} = file), do: File.exists?(Path.join(dir(file), @done))

  @doc "Chapter `index`'s picture; nil until they're made, or when ffmpeg made none for it."
  @spec image(MediaFile.t(), non_neg_integer()) :: Path.t() | nil
  def image(%MediaFile{} = file, index) do
    dir = dir(file)
    image = Path.join(dir, "#{index}.jpg")
    if File.exists?(Path.join(dir, @done)) and File.regular?(image), do: image
  end

  @doc "Whether the file can have pictures: it has chapters and video."
  @spec possible?(MediaFile.t()) :: boolean()
  def possible?(%MediaFile{} = file), do: file.chapters != [] and video(file) != nil

  @doc """
  Makes the file's pictures; returns at once if they're made. A chapter whose picture would be
  past the file's end has none; a file with no chapter before its end can't have any.
  """
  @spec generate(MediaFile.t()) :: :ok | {:error, {:unavailable | :failed, String.t()}}
  def generate(%MediaFile{} = file) do
    dir = dir(file)

    cond do
      File.exists?(Path.join(dir, @done)) -> :ok
      not possible?(file) -> {:error, {:unavailable, "#{file.path} has no chapters or no video"}}
      true -> make(file, dir)
    end
  end

  defp make(file, dir) do
    work = Path.join(Path.dirname(dir), ".work-#{System.unique_integer([:positive])}")
    File.mkdir_p!(work)

    try do
      with :ok <- pictures(file, work) do
        case File.ls!(work) do
          [] ->
            {:error, {:failed, "ffmpeg made no chapter pictures from #{file.path}"}}

          made ->
            File.rm_rf!(dir)
            File.mkdir_p!(dir)
            Enum.each(made, &File.rename!(Path.join(work, &1), Path.join(dir, &1)))
            File.write!(Path.join(dir, @done), "")
        end
      end
    after
      File.rm_rf(work)
    end
  end

  defp pictures(file, work) do
    video = video(file)
    width = width()

    pictured =
      for {_index, chapter} = entry <- chapters(file),
          is_integer(file.duration_ms) and picture_at(chapter) < file.duration_ms,
          do: entry

    Enum.reduce_while(pictured, :ok, fn {index, chapter}, :ok ->
      # -ss before -i seeks to a keyframe rather than decoding up to the time.
      args =
        ~w(-nostdin -hide_banner -v error -y) ++
          ["-ss", secs(picture_at(chapter)), "-i", file.path] ++
          ["-map", "0:#{video.stream_index}", "-an", "-sn", "-dn", "-frames:v", "1"] ++
          ["-vf", "scale=#{width}:-2:flags=bicubic,setsar=1", "-q:v", "3"] ++
          [Path.join(work, "#{index}.jpg")]

      case FFmpeg.run(args, @timeout_ms, nil, fn _line, acc -> acc end) do
        {:ok, nil} ->
          {:cont, :ok}

        {:error, message} ->
          {:halt, {:error, {:failed, "chapter #{index} of #{file.path}: #{message}"}}}
      end
    end)
  end

  defp picture_at(%Chapter{start_ms: start, end_ms: stop}),
    do: start + min(@into_chapter_ms, div(max(stop - start, 0), 4))

  # The first real video stream: not the cover art some files carry as one.
  defp video(%MediaFile{streams: streams}),
    do: Enum.find(streams, &match?(%MediaStream{type: :video, attached_pic: false}, &1))

  defp dir(%MediaFile{} = file) do
    name = "f#{file.id}-#{file.size_bytes}-#{DateTime.to_unix(file.mtime)}-#{width()}"
    Path.join([Application.fetch_env!(:thalia, :data_dir), "chapters", name])
  end

  defp config, do: Application.get_env(:thalia, :chapter_images, [])

  defp secs(ms), do: :erlang.float_to_binary(ms / 1000, decimals: 3)
end
