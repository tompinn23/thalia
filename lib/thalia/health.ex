defmodule Thalia.Health do
  @moduledoc """
  Library health: things in a library that need an admin's attention, worked out when asked
  (nothing is stored). Titles are a library's movies and shows; files are its media files.

    * `:unmatched` - titles with no IMDb, TMDB or TVDB id, theirs or their metadata's
    * `:missing_files` - files the database lists that aren't on disk (each one is checked)
    * `:no_artwork` - titles without a poster
    * `:duplicates` - titles of a kind sharing an id, or a title and year when they have none
    * `:probe_failed` - files FFmpeg couldn't read, with its error
    * `:trickplay_failed` - files ffmpeg made no thumbnails of, as they are now

  A summary is the API's `HealthSummary`:
  `%{library_id: 1, name: "Movies", counts: %{unmatched: 3, missing_files: 0, ...}}`,
  with a count for each of `categories/0`.

  A problem is the API's `HealthProblem`:

      %{
        item_id: 12 | nil,          # the title it concerns, to open it
        item_type: :movie | :show | :season | :episode | nil,
        file_id: 40 | nil,          # the file it concerns
        title: "…",
        subtitle: "2019" | nil,     # a year, or for files the file name
        path: "/mnt/media/…" | nil, # for files
        detail: "…" | nil           # why it's listed
      }

  Category ids are atoms here; the API spells them with hyphens
  (`:missing_files` is `missing-files`).
  """

  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.Media.{Item, Library, MediaFile}
  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Repo
  alias Thalia.Trickplay.Failure

  @categories [
    %{id: :unmatched, label: "Unmatched", hint: "No provider ID"},
    %{id: :missing_files, label: "Missing files", hint: "Not on disk"},
    %{id: :no_artwork, label: "No artwork", hint: "No poster"},
    %{id: :duplicates, label: "Duplicates", hint: "Same title twice"},
    %{id: :probe_failed, label: "Unreadable", hint: "Failed probing"},
    %{id: :trickplay_failed, label: "Trickplay failed", hint: "No thumbnails"}
  ]

  @type category ::
          :unmatched
          | :missing_files
          | :no_artwork
          | :duplicates
          | :probe_failed
          | :trickplay_failed

  @type summary :: %{
          library_id: integer(),
          name: String.t(),
          counts: %{category() => non_neg_integer()}
        }

  @type problem :: %{
          item_id: integer() | nil,
          item_type: :movie | :show | :season | :episode | nil,
          file_id: integer() | nil,
          title: String.t(),
          subtitle: String.t() | nil,
          path: String.t() | nil,
          detail: String.t() | nil
        }

  @doc "The kinds of problem, in the order the page shows them."
  def categories, do: @categories

  @doc "Every library, by name, with how many problems it has of each kind."
  @spec summaries(Scope.t()) :: [summary()]
  def summaries(%Scope{} = _scope) do
    for library <- Repo.all(from l in Library, order_by: l.name) do
      counts = Map.new(@categories, &{&1.id, length(problems(library.id, &1.id))})
      %{library_id: library.id, name: library.name, counts: counts}
    end
  end

  @doc "A page of one library's problems in one category. Options: `:offset`, `:limit`."
  @spec list_problems(Scope.t(), integer(), category(),
          offset: non_neg_integer(),
          limit: pos_integer()
        ) :: %{
          items: [problem()],
          total: non_neg_integer(),
          limit: pos_integer(),
          offset: non_neg_integer()
        }
  def list_problems(%Scope{} = _scope, library_id, category, opts \\ []) do
    limit = Keyword.get(opts, :limit, 100)
    offset = Keyword.get(opts, :offset, 0)
    all = problems(library_id, category)

    %{
      items: all |> Enum.drop(offset) |> Enum.take(limit),
      total: length(all),
      limit: limit,
      offset: offset
    }
  end

  defp problems(library_id, :unmatched) do
    titles(library_id)
    |> where(
      [i, md],
      fragment(
        "coalesce(?, ?, ?, ?, ?, ?) IS NULL",
        md.tmdb_id,
        i.tmdb_id,
        md.imdb_id,
        i.imdb_id,
        md.tvdb_id,
        i.tvdb_id
      )
    )
    |> title_problems()
  end

  defp problems(library_id, :no_artwork) do
    titles(library_id)
    |> where(
      [_i, md],
      is_nil(md.item_id) or fragment("json_extract(?, '$.poster') IS NULL", md.images)
    )
    |> title_problems()
  end

  defp problems(library_id, :duplicates) do
    titles(library_id)
    |> select([i, md], %{
      id: i.id,
      type: i.type,
      title: coalesce(md.title, i.title),
      year: i.year,
      tmdb: coalesce(md.tmdb_id, i.tmdb_id),
      imdb: coalesce(md.imdb_id, i.imdb_id),
      tvdb: coalesce(md.tvdb_id, i.tvdb_id)
    })
    |> Repo.all()
    |> Enum.group_by(&{&1.type, same(&1)})
    |> Enum.filter(fn {_key, rows} -> length(rows) > 1 end)
    |> Enum.sort_by(fn {{_type, same}, _rows} -> same end)
    |> Enum.flat_map(fn {{_type, same}, rows} ->
      rows |> Enum.sort_by(& &1.id) |> Enum.map(&title_problem(&1, same))
    end)
  end

  defp problems(library_id, :probe_failed) do
    from(f in MediaFile,
      where: f.library_id == ^library_id and not is_nil(f.probe_error),
      order_by: f.path,
      select: {f.id, f.path, f.probe_error}
    )
    |> Repo.all()
    |> file_problems()
  end

  defp problems(library_id, :trickplay_failed) do
    # A failure counts while the file is as it was when ffmpeg failed on it.
    from(f in MediaFile,
      join: t in Failure,
      on: t.file_id == f.id and t.size_bytes == f.size_bytes and t.mtime == f.mtime,
      where: f.library_id == ^library_id,
      order_by: f.path,
      select: {f.id, f.path, t.message}
    )
    |> Repo.all()
    |> file_problems()
  end

  defp problems(library_id, :missing_files) do
    from(f in MediaFile,
      where: f.library_id == ^library_id,
      order_by: f.path,
      select: {f.id, f.path}
    )
    |> Repo.all()
    # A stat each, on what may be a slow network share: several at once.
    |> Task.async_stream(fn {_id, path} = file -> {file, File.exists?(path)} end,
      max_concurrency: 16,
      timeout: :infinity
    )
    |> Enum.flat_map(fn {:ok, {{id, path}, exists?}} ->
      if exists?, do: [], else: [{id, path, "Not on disk"}]
    end)
    |> file_problems()
  end

  # The library's movies and shows, with their metadata (`md`, which may be missing).
  defp titles(library_id) do
    from(i in Item,
      left_join: md in ItemMetadata,
      on: md.item_id == i.id,
      where: i.library_id == ^library_id and is_nil(i.parent_id) and i.type in [:movie, :show],
      order_by: [i.sort_title, i.id]
    )
  end

  defp title_problems(query) do
    query
    |> select([i, md], %{id: i.id, type: i.type, title: coalesce(md.title, i.title), year: i.year})
    |> Repo.all()
    |> Enum.map(&title_problem(&1, nil))
  end

  defp title_problem(row, detail) do
    %{
      item_id: row.id,
      item_type: row.type,
      file_id: nil,
      title: row.title,
      subtitle: row.year && Integer.to_string(row.year),
      path: nil,
      detail: detail
    }
  end

  # What two titles have in common when they're the same: an id, else their title and year.
  defp same(%{tmdb: tmdb}) when is_binary(tmdb), do: "tmdb " <> tmdb
  defp same(%{imdb: imdb}) when is_binary(imdb), do: "imdb " <> imdb
  defp same(%{tvdb: tvdb}) when is_binary(tvdb), do: "tvdb " <> tvdb

  defp same(%{title: title, year: year}),
    do: String.trim("#{title |> String.trim() |> String.downcase()} #{year}")

  # Files as problems, named after the title they belong to (the first, by id), else their own name.
  defp file_problems(files) do
    titles = file_titles(Enum.map(files, &elem(&1, 0)))

    for {id, path, detail} <- files do
      name = Path.basename(path)

      case titles[id] do
        nil ->
          %{
            item_id: nil,
            item_type: nil,
            file_id: id,
            title: name,
            subtitle: nil,
            path: path,
            detail: detail
          }

        item ->
          %{
            item_id: item.id,
            item_type: item.type,
            file_id: id,
            title: item.title,
            subtitle: name,
            path: path,
            detail: detail
          }
      end
    end
  end

  defp file_titles([]), do: %{}

  defp file_titles(file_ids) do
    from(l in "item_files",
      join: i in Item,
      on: i.id == l.item_id,
      left_join: md in ItemMetadata,
      on: md.item_id == i.id,
      where: l.file_id in ^file_ids,
      order_by: [l.file_id, i.id],
      select: {l.file_id, %{id: i.id, type: i.type, title: coalesce(md.title, i.title)}}
    )
    |> Repo.all()
    # The first item each file belongs to.
    |> Enum.reverse()
    |> Map.new()
  end
end
