defmodule Thalia.Audiobooks do
  @moduledoc """
  Audiobooks: one item whose files are its parts, played one after another, as opposed to a
  movie's files, which are versions of the same thing.

  A book's timeline runs through its parts in order (`order/1`): a position in the book is a
  position in that timeline, which is what watch progress stores. Its chapters are each part's
  own chapters moved to where the part starts; a part without chapters is one chapter, named by
  its title tag or file name (`chapters/1`).

  Also the reading of the tags audiobooks are tagged with, shared by the scanner
  (`Thalia.Scanner.Audiobooks`) and metadata (`Thalia.Metadata.Audiobook`).
  """

  alias Thalia.Media.{Chapter, MediaFile}

  @typedoc "A part of a book and where in the book it starts."
  @type part :: %{
          file: MediaFile.t(),
          index: non_neg_integer(),
          start_ms: non_neg_integer(),
          duration_ms: non_neg_integer(),
          title: String.t()
        }

  @typedoc "A chapter on the book's timeline; `part` is the index of the part it's in."
  @type chapter :: %{
          index: non_neg_integer(),
          title: String.t(),
          start_ms: non_neg_integer(),
          end_ms: non_neg_integer(),
          part: non_neg_integer()
        }

  # "Disc 2", "CD 02", "Disk-3": a folder of one disc of a book.
  @disc_folder ~r/^(?:dis[ck]|cd)[\s._-]*(\d{1,3})$/i

  @doc "Whether a folder holds one disc of a book (\"CD 2\", \"Disc 03\"), and which."
  @spec disc_folder(String.t()) :: pos_integer() | nil
  def disc_folder(name) do
    case Regex.run(@disc_folder, String.trim(name), capture: :all_but_first) do
      [n] -> String.to_integer(n)
      nil -> nil
    end
  end

  @doc """
  A book's files in playing order: by disc (the tag, else a disc folder), then track number,
  then path, with numbers in names compared as numbers ("Part 2" before "Part 10").
  """
  @spec order([file]) :: [file] when file: %{path: String.t(), tags: map()}
  def order(files), do: Enum.sort_by(files, &order_key/1)

  defp order_key(%{path: path, tags: tags}) do
    disc = number(tags["disc"]) || disc_folder(Path.basename(Path.dirname(path))) || 0
    track = number(tags["track"]) || 0
    {disc, track, natural(path)}
  end

  @doc ~S'The leading number of a tag: "3/12" -> 3, "03" -> 3; nil for none.'
  @spec number(String.t() | nil) :: non_neg_integer() | nil
  def number(nil), do: nil

  def number(text) do
    case Integer.parse(String.trim(text)) do
      {n, _rest} when n >= 0 -> n
      _ -> nil
    end
  end

  @doc ~S'A year from a date tag: "2004", "2004-05-01" -> 2004.'
  @spec year(String.t() | nil) :: integer() | nil
  def year(nil), do: nil

  def year(text) do
    case Regex.run(~r/\b(1[5-9]\d\d|20\d\d)\b/, text, capture: :all_but_first) do
      [year] -> String.to_integer(year)
      nil -> nil
    end
  end

  # Text and numbers apart, numbers as integers, so lists compare naturally.
  defp natural(text) do
    ~r/\d+/
    |> Regex.split(String.downcase(text), include_captures: true, trim: true)
    |> Enum.map(fn chunk ->
      case Integer.parse(chunk) do
        {n, ""} -> n
        _ -> chunk
      end
    end)
  end

  @doc "The first tag among `names` that a file has."
  @spec tag(%{tags: map()} | map(), [String.t()]) :: String.t() | nil
  def tag(%{tags: tags}, names), do: tag(tags, names)
  def tag(tags, names) when is_map(tags), do: Enum.find_value(names, &tags[&1])

  @doc """
  The parts of a book from its files, in order, each with where it starts in the book. A part
  whose length isn't known counts as none long.
  """
  @spec parts([MediaFile.t()]) :: [part()]
  def parts(files) do
    {parts, _end} =
      files
      |> order()
      |> Enum.with_index()
      |> Enum.map_reduce(0, fn {file, index}, start ->
        duration = file.duration_ms || 0

        part = %{
          file: file,
          index: index,
          start_ms: start,
          duration_ms: duration,
          title: part_title(file, index)
        }

        {part, start + duration}
      end)

    parts
  end

  @doc "The book's chapters, on its timeline, in order (see the module docs)."
  @spec chapters([part()]) :: [chapter()]
  def chapters(parts) do
    parts
    |> Enum.flat_map(fn part ->
      case Enum.filter(part.file.chapters, &(&1.end_ms > &1.start_ms)) do
        [] ->
          [{part.title, part.start_ms, part.start_ms + part.duration_ms, part.index}]

        chapters ->
          chapters
          |> Enum.sort_by(& &1.start_ms)
          |> Enum.with_index(1)
          |> Enum.map(fn {%Chapter{} = c, n} ->
            # Chapters past the part's end (a broken chapter table) stop where it does.
            stop = if part.duration_ms > 0, do: min(c.end_ms, part.duration_ms), else: c.end_ms
            title = c.title || chapter_title(part, n, length(chapters))
            {title, part.start_ms + c.start_ms, part.start_ms + stop, part.index}
          end)
      end
    end)
    |> Enum.with_index()
    |> Enum.map(fn {{title, start, stop, part}, index} ->
      %{index: index, title: title, start_ms: start, end_ms: stop, part: part}
    end)
  end

  defp chapter_title(part, n, 1), do: part.title || "Chapter #{n}"
  defp chapter_title(_part, n, _count), do: "Chapter #{n}"

  # Its title tag, else its file name, else "Part N".
  defp part_title(file, index) do
    tag(file, ["title"]) ||
      case file.path |> Path.basename() |> Path.rootname() |> String.trim() do
        "" -> "Part #{index + 1}"
        name -> name
      end
  end

  @doc """
  Where `position_ms` in a book falls: the part, and the position in it. Past the end, the end
  of the last part; nil for a book without parts.
  """
  @spec locate([part()], non_neg_integer()) :: {part(), non_neg_integer()} | nil
  def locate([], _position_ms), do: nil

  def locate(parts, position_ms) do
    part =
      Enum.find(parts, List.last(parts), fn part ->
        position_ms < part.start_ms + part.duration_ms
      end)

    {part, min(max(position_ms - part.start_ms, 0), part.duration_ms)}
  end

  @doc """
  The MIME type a browser is asked about for a part (`HTMLMediaElement.canPlayType`), from its
  container and audio codec; nil when there's no plain-file type for it.
  """
  @spec mime_type(MediaFile.t()) :: String.t() | nil
  def mime_type(%MediaFile{} = file) do
    codec =
      Enum.find_value(file.streams, fn stream -> stream.type == :audio && stream.codec end)

    case {file.container, codec} do
      {"mp3", _} -> "audio/mpeg"
      {"mov,mp4,m4a,3gp,3g2,mj2", "aac"} -> ~s(audio/mp4; codecs="mp4a.40.2")
      {"mov,mp4,m4a,3gp,3g2,mj2", "mp3"} -> ~s(audio/mp4; codecs="mp4a.6B")
      {"mov,mp4,m4a,3gp,3g2,mj2", "alac"} -> ~s(audio/mp4; codecs="alac")
      {"mov,mp4,m4a,3gp,3g2,mj2", "flac"} -> ~s(audio/mp4; codecs="flac")
      {"mov,mp4,m4a,3gp,3g2,mj2", "opus"} -> ~s(audio/mp4; codecs="opus")
      {"flac", _} -> "audio/flac"
      {"ogg", "opus"} -> ~s(audio/ogg; codecs="opus")
      {"ogg", "vorbis"} -> ~s(audio/ogg; codecs="vorbis")
      {"ogg", "flac"} -> ~s(audio/ogg; codecs="flac")
      {"matroska,webm", "opus"} -> ~s(audio/webm; codecs="opus")
      {"aac", _} -> "audio/aac"
      {"wav", _} -> "audio/wav"
      _ -> nil
    end
  end
end
