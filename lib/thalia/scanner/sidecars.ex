defmodule Thalia.Scanner.Sidecars do
  @moduledoc """
  Pairs subtitle files with the video they belong to, and reads what their names say.
  Understood:

    * `Movie (2001).srt`, `Movie (2001).en.srt`, `Movie (2001).English.forced.srt`,
      `Movie (2001).en.sdh.ass`, `Movie (2001).en.hi.srt` (Bazarr),
      `Movie (2001).de.default.srt`: the video's name, then language, flags and any title,
      in any order.
    * `Subs/2_English.srt` next to a single video, and `Subs/<video name>/2_English.srt`
      (how many releases ship them).
    * Any subtitle in a folder with only one video, whatever its name.

  A subtitle that matches more than one video's name goes to the longest
  (`Movie.Extended.en.srt` is the Extended cut's); one that matches none is ignored.
  """

  alias Thalia.Scanner.Languages

  @extensions ~w(.srt .ass .ssa .vtt)
  @subs_dirs ~w(subs subtitles sub)
  @hearing_impaired ~w(sdh cc hi)

  @typedoc "A subtitle file as the walk found it."
  @type found :: %{path: String.t(), size: integer(), mtime: DateTime.t()}

  @typedoc "A subtitle paired with its video: a `subtitle_files` row."
  @type subtitle :: %{
          file_id: integer(),
          path: String.t(),
          size_bytes: integer(),
          mtime: DateTime.t(),
          codec: String.t(),
          language: String.t() | nil,
          title: String.t() | nil,
          default: boolean(),
          forced: boolean()
        }

  @doc "Whether the file name is a subtitle's."
  @spec subtitle?(String.t()) :: boolean()
  def subtitle?(name), do: String.downcase(Path.extname(name)) in @extensions

  @doc "The subtitles that belong to one of `videos` (path => media file id)."
  @spec match(%{String.t() => integer()}, [found()]) :: [subtitle()]
  def match(videos, subtitles) do
    by_dir =
      Enum.group_by(
        videos,
        fn {path, _id} -> Path.dirname(path) end,
        fn {path, id} -> %{id: id, base: base_name(path)} end
      )

    Enum.flat_map(subtitles, fn found ->
      case owner(by_dir, found.path) do
        nil -> []
        {video, tokens} -> [describe(video.id, found, tokens)]
      end
    end)
  end

  # The subtitle's video and the name's tokens that describe it
  defp owner(by_dir, path) do
    name = base_name(path)
    dir = Path.dirname(path)
    here = Map.get(by_dir, dir, [])

    cond do
      named = longest_prefix(here, name) ->
        {named, tokens(String.slice(name, String.length(named.base)..-1//1))}

      match?([_], here) ->
        {hd(here), tokens(name)}

      true ->
        subs_folder_owner(by_dir, dir, name)
    end
  end

  # Movie/Subs/2_English.srt, or Season/Subs/<episode>/2_English.srt
  defp subs_folder_owner(by_dir, dir, name) do
    parent = Path.dirname(dir)
    dir_name = Path.basename(dir)

    video =
      cond do
        subs_dir?(dir_name) ->
          case Map.get(by_dir, parent, []) do
            [only] -> only
            _ -> nil
          end

        subs_dir?(Path.basename(parent)) ->
          by_dir
          |> Map.get(Path.dirname(parent), [])
          |> Enum.find(&(String.downcase(&1.base) == String.downcase(dir_name)))

        true ->
          nil
      end

    if video, do: {video, tokens(name)}
  end

  defp subs_dir?(name), do: String.downcase(name) in @subs_dirs

  # The video whose name the subtitle's starts with, followed by a dot or nothing; the
  # longest wins.
  defp longest_prefix(videos, name) do
    lower = String.downcase(name)

    videos
    |> Enum.filter(fn video ->
      base = String.downcase(video.base)
      lower == base or String.starts_with?(lower, base <> ".")
    end)
    |> Enum.max_by(&String.length(&1.base), fn -> nil end)
  end

  # ".en.forced" -> ["en", "forced"]; "2_English" -> ["2", "English"]
  defp tokens(rest) do
    rest |> String.split([".", "_"]) |> Enum.map(&String.trim/1) |> Enum.reject(&(&1 == ""))
  end

  defp describe(file_id, found, tokens) do
    read =
      Enum.reduce(
        tokens,
        %{language: nil, forced: false, default: false, hearing_impaired: false, title: []},
        &read_token/2
      )

    title = read.title |> Enum.reverse() |> Enum.join(" ")

    title =
      cond do
        not read.hearing_impaired -> title
        title == "" -> "SDH"
        true -> title <> " (SDH)"
      end

    %{
      file_id: file_id,
      path: found.path,
      size_bytes: found.size,
      mtime: found.mtime,
      codec: codec(found.path),
      language: read.language,
      title: if(title == "", do: nil, else: title),
      default: read.default,
      forced: read.forced
    }
  end

  defp read_token(token, read) do
    lower = String.downcase(token)

    cond do
      lower in ["forced", "foreign"] ->
        %{read | forced: true}

      lower == "default" ->
        %{read | default: true}

      # "hi" alone is Hindi; after a language, Bazarr's hearing impaired
      lower in @hearing_impaired and (read.language != nil or lower != "hi") ->
        %{read | hearing_impaired: true}

      is_nil(read.language) and Languages.code(lower) != nil ->
        %{read | language: Languages.code(lower)}

      # "2_English": the 2 is only an ordinal
      lower =~ ~r/^\d+$/ ->
        read

      true ->
        %{read | title: [token | read.title]}
    end
  end

  # FFmpeg's codec name for a subtitle file's extension
  defp codec(path) do
    case String.downcase(Path.extname(path)) do
      ".srt" -> "subrip"
      ".vtt" -> "webvtt"
      "." <> other -> other
    end
  end

  defp base_name(path), do: path |> Path.basename() |> Path.rootname()
end
