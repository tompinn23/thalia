defmodule Thalia.Scanner.Audiobooks do
  @moduledoc """
  Plans an audiobook library's items: which files make up each book, and what the book is
  called, who wrote and read it, and which series it's in. Pure, like the rest of
  `Thalia.Scanner.Organize`, which calls it for libraries of type `:audiobooks`.

  The layout it expects is the one audiobook managers write:

      Author/Book Title/01.mp3, 02.mp3 ...          a book in parts
      Author/Book Title/CD 1/01.mp3, CD 2/01.mp3    a book in disc folders
      Author/Series/Book 2 - Title/book.m4b         a book in a series
      Author/Book One.m4b, Author/Book Two.m4b      single-file books side by side
      Book.m4b                                      a book loose in the library folder

  ## Which files are one book

  The files in one folder (disc folders counting as their parent) are one book, except:

    * files tagged with different albums are different books: the album is the book title,
      with a trailing "(Disc 2)" or the like ignored;
    * an untagged `.m4b`, `.m4a` or file loose in a library folder is a book of its own.

  A folder holding one book is the book's folder: its name names the book when the tags don't,
  and the folders above it are the author's, then the series'. A folder holding several books
  is the author's (or, below one, the series') folder.

  ## What a book is called

  Tags first, then names. Title: the album, or for a single file its title tag, else the book
  folder's (or file's) name. Author: album artist, artist or author. Narrator: narrator,
  composer or performer, else a name in curly braces in the folder name ("Title {Read By}").
  Series: the series or movement-name tag, else the series folder. A folder name can carry the
  position in the series and the year: "Book 2 - Title", "02. Title", "1999 - Title",
  "Title (1999)".
  """

  alias Thalia.Audiobooks
  alias Thalia.Scanner.SortTitles

  @typedoc "A probed audio file: its id, absolute path, tags and path below its library folder."
  @type file :: %{
          id: integer(),
          path: String.t(),
          tags: %{String.t() => String.t()},
          parts: [String.t()]
        }

  @single_file_exts ~w(.m4b .m4a)
  @title_tags ["album"]
  @author_tags ["album_artist", "albumartist", "artist", "author"]
  @narrator_tags ["narrator", "narratedby", "composer", "performer"]
  @series_tags ["series", "mvnm", "show"]
  @position_tags ["series-part", "series_part", "seriespart", "mvin", "episode_id"]

  # A "(Disc 2)", ", CD 3" or " - Part 1 of 4" ending an album.
  @disc_suffix ~r/[\s,:-]*[\(\[]?\s*(?:dis[ck]|cd)\s*\d+(?:\s*(?:of|\/)\s*\d+)?\s*[\)\]]?\s*$/i
  @narrator_braces ~r/\s*\{([^}]+)\}\s*/
  @leading_position ~r/^(?:book|vol(?:ume)?\.?|part|#)?\s*(\d{1,3}(?:\.\d+)?)(?:\s*[-:_)]\s*|\.\s+)(.+)$/i
  @trailing_position ~r/^(.+?)[\s,:-]+(?:book|vol(?:ume)?\.?|#)\s*(\d{1,3}(?:\.\d+)?)$/i
  @leading_year ~r/^((?:1[5-9]|20)\d\d)\s*[-.:_]\s*(.+)$/
  @trailing_year ~r/^(.+?)\s*[\(\[]((?:1[5-9]|20)\d\d)[\)\]]$/

  @doc """
  Each book as `{node, file_ids}`: the item node to save (see `Thalia.Scanner.Organize`) and
  the files that are its parts. Files with the same book key (the same author and title in two
  places) are one book.
  """
  @spec plan([file()]) :: [{map(), [integer()]}]
  def plan(files) do
    files
    |> Enum.group_by(&folder/1)
    |> Enum.flat_map(fn {dirs, in_folder} ->
      groups = Enum.group_by(in_folder, &book_of(&1, dirs))
      own_folder? = map_size(groups) == 1 and dirs != []

      Enum.map(groups, fn {_book, book_files} -> book(book_files, dirs, own_folder?) end)
    end)
    |> Enum.group_by(fn {node, _ids} -> node.key end)
    |> Enum.map(fn {_key, [{node, _} | _] = books} ->
      {node, Enum.flat_map(books, &elem(&1, 1))}
    end)
  end

  # The folders below the library folder a file's book is in: disc folders are their parent's.
  defp folder(%{parts: parts}) do
    dirs = Enum.drop(parts, -1)

    case List.last(dirs) do
      nil ->
        []

      last ->
        if Audiobooks.disc_folder(last) && length(dirs) > 1, do: Enum.drop(dirs, -1), else: dirs
    end
  end

  # Which book of its folder a file is in.
  defp book_of(file, dirs) do
    ext = file.path |> Path.extname() |> String.downcase()

    case album(file) do
      nil when dirs == [] or ext in @single_file_exts -> {:file, file.path}
      nil -> :folder
      album -> {:album, String.downcase(album)}
    end
  end

  defp album(file) do
    case Audiobooks.tag(file, @title_tags) do
      nil -> nil
      album -> album |> String.replace(@disc_suffix, "") |> String.trim() |> blank_to_nil()
    end
  end

  defp book(files, dirs, own_folder?) do
    [first | _] = files = Audiobooks.order(files)

    {containers, folder_name} =
      if own_folder?, do: {Enum.drop(dirs, -1), List.last(dirs)}, else: {dirs, nil}

    name_source =
      folder_name || (length(files) == 1 && first.path |> Path.basename() |> Path.rootname())

    named = if name_source, do: parse_name(name_source), else: %{}

    title =
      album(first) ||
        (length(files) == 1 && Audiobooks.tag(first, ["title"])) ||
        named[:title] ||
        first.path |> Path.dirname() |> Path.basename()

    author = Audiobooks.tag(first, @author_tags) || Enum.at(containers, 0)
    series = Audiobooks.tag(first, @series_tags) || Enum.at(containers, 1)

    position =
      case Audiobooks.tag(first, @position_tags) do
        nil -> named[:position]
        text -> parse_position(text) || named[:position]
      end

    node = %{
      key: key(author, title),
      parent_key: nil,
      type: :audiobook,
      title: title,
      sort_title: SortTitles.of(title),
      year:
        Audiobooks.year(Audiobooks.tag(first, ["date", "year", "originaldate"])) || named[:year],
      season_number: nil,
      episode_number: nil,
      imdb_id: nil,
      tmdb_id: nil,
      tvdb_id: nil,
      author: author,
      narrator: Audiobooks.tag(first, @narrator_tags) || named[:narrator],
      series: series,
      series_position: series && position
    }

    {node, Enum.map(files, & &1.id)}
  end

  @doc """
  What a book folder's or file's name says: its title, and maybe its position in a series,
  year and narrator. `"Book 2 - The Two Towers {Rob Inglis}"` ->
  `%{title: "The Two Towers", position: 2.0, narrator: "Rob Inglis"}`.
  """
  @spec parse_name(String.t()) :: %{
          title: String.t(),
          position: float() | nil,
          year: integer() | nil,
          narrator: String.t() | nil
        }
  def parse_name(name) do
    {narrator, rest} =
      case Regex.run(@narrator_braces, name, capture: :all_but_first) do
        [narrator] -> {String.trim(narrator), Regex.replace(@narrator_braces, name, " ")}
        nil -> {nil, name}
      end

    rest = String.trim(rest)

    {year, rest} =
      case Regex.run(@leading_year, rest, capture: :all_but_first) do
        [year, title] ->
          {String.to_integer(year), title}

        nil ->
          case Regex.run(@trailing_year, rest, capture: :all_but_first) do
            [title, year] -> {String.to_integer(year), title}
            nil -> {nil, rest}
          end
      end

    {position, rest} =
      case Regex.run(@leading_position, rest, capture: :all_but_first) do
        [position, title] ->
          {parse_position(position), title}

        nil ->
          case Regex.run(@trailing_position, rest, capture: :all_but_first) do
            [title, position] -> {parse_position(position), title}
            nil -> {nil, rest}
          end
      end

    title = rest |> String.trim() |> blank_to_nil() || String.trim(name)
    %{title: title, position: position, year: year, narrator: narrator}
  end

  defp parse_position(text) do
    case Float.parse(String.trim(text)) do
      {position, _rest} when position >= 0 -> position
      _ -> nil
    end
  end

  @doc ~S(A book's identity in its library: `"audiobook:jrrtolkien:thetwotowers"`.)
  @spec key(String.t() | nil, String.t()) :: String.t()
  def key(author, title),
    do: "audiobook:#{SortTitles.key_of(author || "")}:#{SortTitles.key_of(title)}"

  defp blank_to_nil(""), do: nil
  defp blank_to_nil(text), do: text
end
