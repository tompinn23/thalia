defmodule Thalia.Scanner.Organize do
  @moduledoc """
  Builds a library's item tree (show/season/episode or movie) from its media files' paths;
  for an audiobook library, its books, from the files' paths and tags
  (`Thalia.Scanner.Audiobooks`).

  Names are read with the library's naming templates first and the built-in
  `Thalia.Scanner.Names` patterns as a fallback. Files in extras folders and samples are
  skipped; anything that cannot be placed is counted, with examples, in the plan.
  """

  import Ecto.Query

  require Logger

  alias Thalia.Media.LibraryNaming
  alias Thalia.Media.MediaFile
  alias Thalia.Media.Library
  alias Thalia.Repo
  alias Thalia.Scanner.NamingTemplate
  alias Thalia.Scanner.SortTitles
  alias Thalia.Scanner.Names
  alias Thalia.Scanner.ItemSync
  alias Thalia.Scanner.Audiobooks

  @max_examples 50

  @typedoc "An item to create or keep, identified by `key` until it has a database id."
  @type item_node :: %{
          key: String.t(),
          parent_key: String.t() | nil,
          type: Thalia.Media.Item.item_type(),
          title: String.t(),
          sort_title: String.t(),
          year: integer() | nil,
          season_number: non_neg_integer() | nil,
          episode_number: non_neg_integer() | nil,
          imdb_id: String.t() | nil,
          tmdb_id: String.t() | nil,
          tvdb_id: String.t() | nil,
          author: String.t() | nil,
          narrator: String.t() | nil,
          series: String.t() | nil,
          series_position: float() | nil
        }

  @typedoc "A media file to place: its id, absolute path and tags (audiobooks read them)."
  @type file :: %{optional(:tags) => map(), id: integer(), path: String.t()}

  @typedoc "What planning needs from a library."
  @type library :: %{type: Thalia.Media.Library.library_type(), roots: [%{path: String.t()}]}

  @typedoc "The library's compiled naming templates; nil where it has none."
  @type templates :: %{
          show_folder: NamingTemplate.t() | nil,
          season_folder: NamingTemplate.t() | nil,
          episode: NamingTemplate.t() | nil,
          movie_folder: NamingTemplate.t() | nil,
          movie_file: NamingTemplate.t() | nil
        }

  @typedoc "One file's outcome: its items, links and whether a template read it, or why not."
  @type planned ::
          {:placed, [item_node(), ...], [{integer(), String.t()}, ...], boolean()}
          | {:unmatched, String.t()}

  @typedoc """
  The items for a library by key, the file-to-item links, and counts: files read by a
  template or by the built-in patterns, extras/samples skipped, files that couldn't be
  placed, and up to #{@max_examples} of those as "path (reason)".
  """
  @type plan :: %{
          nodes: %{optional(String.t()) => item_node()},
          links: [{integer(), String.t()}],
          by_template: non_neg_integer(),
          by_fallback: non_neg_integer(),
          skipped: non_neg_integer(),
          unmatched: non_neg_integer(),
          examples: [String.t()]
        }

  @empty_plan %{
    nodes: %{},
    links: [],
    by_template: 0,
    by_fallback: 0,
    skipped: 0,
    unmatched: 0,
    examples: []
  }

  @blank_node %{
    key: nil,
    parent_key: nil,
    type: nil,
    title: nil,
    sort_title: nil,
    year: nil,
    season_number: nil,
    episode_number: nil,
    imdb_id: nil,
    tmdb_id: nil,
    tvdb_id: nil,
    author: nil,
    narrator: nil,
    series: nil,
    series_position: nil
  }

  @typedoc "A show or movie name, as `Names.parse_name/1` returns it."
  @type name :: %{
          name: String.t(),
          year: integer() | nil,
          ids: %{optional(String.t()) => String.t()}
        }

  @typedoc "What an episode file's name says; `show` is nil when it doesn't name the show."
  @type episode :: %{
          season: non_neg_integer(),
          episodes: [non_neg_integer(), ...],
          title: String.t() | nil,
          show: name() | nil,
          templated: boolean()
        }

  @doc """
  Organizes a library's probed files into its item tree and saves it (see
  `Thalia.Scanner.ItemSync`). Logs a summary and returns what changed.
  """
  @spec organize(integer()) :: ItemSync.counts()
  def organize(library_id) do
    started = DateTime.utc_now()
    library = Repo.get!(Library, library_id) |> Repo.preload(:roots)

    files =
      from(f in MediaFile,
        where: f.library_id == ^library_id and is_nil(f.probe_error),
        select: %{id: f.id, path: f.path, tags: f.tags},
        order_by: f.path
      )
      |> Repo.all()

    naming = library.naming || %LibraryNaming{}

    templates =
      naming
      |> Map.from_struct()
      |> Map.new(fn {field, source} -> {field, compile!(source)} end)

    plan = plan(library, files, templates)
    {:ok, counts} = ItemSync.sync(library.id, plan)

    Logger.info(
      "Organized #{library.name} in #{DateTime.diff(DateTime.utc_now(), started, :millisecond)} ms: " <>
        "#{counts.created} created, #{counts.updated} updated, #{counts.removed} removed, " <>
        "#{counts.links_added} links added, #{counts.links_removed} removed; " <>
        "#{plan.by_template} by template, #{plan.by_fallback} by fallback, " <>
        "#{plan.skipped} skipped, #{plan.unmatched} unmatched" <>
        Enum.map_join(plan.examples, "", &"\n  #{&1}")
    )

    counts
  end

  defp compile!(nil), do: nil

  defp compile!(source) do
    {:ok, template} = NamingTemplate.compile(source)
    template
  end

  @doc "Plans the item tree for `files` of `library`. Pure: nothing is read or written."
  @spec plan(library(), [file()], templates()) :: plan()
  def plan(%{type: :audiobooks} = library, files, _templates) do
    {placed, outside} =
      Enum.reduce(files, {[], []}, fn file, {placed, outside} ->
        case relative_parts(library.roots, file.path) do
          nil ->
            {placed, [file | outside]}

          parts ->
            file = file |> Map.put_new(:tags, %{}) |> Map.put(:parts, parts)
            {[file | placed], outside}
        end
      end)

    plan =
      Enum.reduce(Enum.reverse(outside), @empty_plan, fn file, plan ->
        add_unmatched(plan, "#{file.path} (outside the library root)")
      end)

    Enum.reduce(Audiobooks.plan(placed), plan, fn {node, file_ids}, plan ->
      %{
        plan
        | nodes: Map.put(plan.nodes, node.key, node),
          links: Enum.map(file_ids, &{&1, node.key}) ++ plan.links,
          by_fallback: plan.by_fallback + length(file_ids)
      }
    end)
  end

  def plan(library, files, templates),
    do: Enum.reduce(files, @empty_plan, &plan_file(&2, &1, library, templates))

  # Adds one file to the plan: skipped, placed, or counted as unmatched.
  @spec plan_file(plan(), file(), library(), templates()) :: plan()
  defp plan_file(plan, file, library, templates) do
    case relative_parts(library.roots, file.path) do
      nil ->
        add_unmatched(plan, "#{file.path} (outside the library root)")

      parts ->
        {file_name, dirs} = List.pop_at(parts, -1)
        base = Path.rootname(file_name)

        if Enum.any?(dirs, &Names.extras_dir?/1) or Names.sample?(base) do
          %{plan | skipped: plan.skipped + 1}
        else
          planned =
            case library.type do
              :movies ->
                plan_movie(file.id, dirs, base, templates)

              :shows ->
                plan_episode(file.id, dirs, base, templates)
            end

          case planned do
            {:placed, nodes, links, templated} ->
              counter = if templated, do: :by_template, else: :by_fallback

              plan = Map.update!(plan, counter, &(&1 + 1))

              nodes =
                Enum.reduce(nodes, plan.nodes, fn node, acc ->
                  put_node(acc, node)
                end)

              %{plan | nodes: nodes, links: links ++ plan.links}

            {:unmatched, reason} ->
              add_unmatched(plan, "#{Enum.join(parts, "/")} (#{reason})")
          end
        end
    end
  end

  # Adds a node unless its key is taken; a real episode title replaces an "Episode N"
  # placeholder from an earlier multi-episode file.
  @spec put_node(%{optional(String.t()) => item_node()}, item_node()) ::
          %{optional(String.t()) => item_node()}
  defp put_node(nodes, node) do
    case Map.get(nodes, node.key) do
      nil ->
        Map.put(nodes, node.key, node)

      %{type: :episode, title: "Episode " <> _} ->
        if(String.starts_with?(node.title, "Episode "),
          do: nodes,
          else: Map.put(nodes, node.key, node)
        )

      _existing ->
        nodes
    end
  end

  # Counts an unmatched file, keeping its text as an example while there are few.
  @spec add_unmatched(plan(), String.t()) :: plan()
  defp add_unmatched(plan, text) do
    examples =
      if length(plan.examples) < @max_examples do
        plan.examples ++ [text]
      else
        plan.examples
      end

    %{plan | unmatched: plan.unmatched + 1, examples: examples}
  end

  # The path's parts below its library root (the longest root containing it), or nil.
  @spec relative_parts([%{path: String.t()}], String.t()) :: [String.t()] | nil
  defp relative_parts(roots, path) do
    parts = Path.split(path)

    roots
    |> Enum.map(&Path.split(&1.path))
    |> Enum.filter(&List.starts_with?(parts, &1))
    |> Enum.map(&Enum.drop(parts, length(&1)))
    |> Enum.min_by(&length/1, fn -> nil end)
  end

  # A movie file: named by its folder when that has a year or ids ("Alien (1979)"),
  # else by the file ("Sci-Fi/Alien (1979).mkv"); ids from both are kept.
  @spec plan_movie(integer(), [String.t()], String.t(), templates()) :: planned()
  defp plan_movie(file_id, dirs, base, templates) do
    {file_name, file_templated} = read_name(templates.movie_file, base)

    {folder_name, folder_templated} =
      case List.last(dirs) do
        nil -> {nil, false}
        folder -> read_name(templates.movie_folder, folder)
      end

    {name, templated} =
      cond do
        folder_name != nil && (folder_name.year != nil || map_size(folder_name.ids) > 0) ->
          {merge_ids(folder_name, file_name), folder_templated}

        folder_name == nil || file_name.year != nil ->
          {merge_ids(file_name, folder_name), file_templated}

        true ->
          {merge_ids(folder_name, file_name), folder_templated}
      end

    key = key(:movie, name)

    case String.trim(name.name) do
      "" ->
        {:unmatched, "no movie title"}

      _something ->
        {:placed,
         [
           %{
             @blank_node
             | key: key,
               parent_key: nil,
               type: :movie,
               title: name.name,
               sort_title: SortTitles.of(name.name),
               year: name.year,
               season_number: nil,
               episode_number: nil,
               imdb_id: name.ids["imdb"],
               tmdb_id: name.ids["tmdb"],
               tvdb_id: name.ids["tvdb"]
           }
         ], [{file_id, key}], templated}
    end
  end

  # An episode file: the show from the top folder (else the file name), the season from
  # the file name (else its season folder); one episode node and link per episode number.
  @spec plan_episode(integer(), [String.t()], String.t(), templates()) :: planned()
  defp plan_episode(file_id, dirs, base, templates) do
    {show, folder_season} =
      case dirs do
        [] ->
          {nil, nil}

        [show_folder] ->
          {show, _templated} = read_name(templates.show_folder, show_folder)
          {show, nil}

        [show_folder | _rest] ->
          {show, _templated} = read_name(templates.show_folder, show_folder)
          {show, read_season(templates.season_folder, List.last(dirs))}
      end

    with {:ok, episode} <- read_episode(templates.episode, base, folder_season),
         {:ok, show} <- pick_show(show, episode) do
      season = episode.season
      show_key = key(:show, show)
      season_key = "#{show_key}/season:#{season}"

      show_node =
        Map.merge(@blank_node, %{
          key: show_key,
          type: :show,
          title: show.name,
          sort_title: SortTitles.of(show.name),
          year: show.year,
          imdb_id: show.ids["imdb"],
          tmdb_id: show.ids["tmdb"],
          tvdb_id: show.ids["tvdb"]
        })

      season_node =
        Map.merge(@blank_node, %{
          key: season_key,
          parent_key: show_key,
          type: :season,
          title: if(season == 0, do: "Specials", else: "Season #{season}"),
          sort_title: SortTitles.number(season),
          season_number: season
        })

      episode_nodes =
        for n <- episode.episodes do
          Map.merge(@blank_node, %{
            key: episode_key(show_key, season, n),
            parent_key: season_key,
            type: :episode,
            title:
              if(length(episode.episodes) == 1 and episode.title != nil,
                do: episode.title,
                else: "Episode #{n}"
              ),
            sort_title: SortTitles.number(n),
            season_number: season,
            episode_number: n
          })
        end

      links = for n <- episode.episodes, do: {file_id, episode_key(show_key, season, n)}

      {:placed, [show_node, season_node | episode_nodes], links, episode.templated}
    else
      {:error, reason} -> {:unmatched, reason}
    end
  end

  @doc """
  An item's stable identity: an external id when the name has one (so renaming the folder
  keeps the item), otherwise title and year. `"show:imdb:tt0436992"`, `"movie:alien:1979"`.
  """
  @spec key(Thalia.Media.Item.item_type(), name()) :: String.t()
  def key(type, name) do
    Enum.find_value(["imdb", "tvdb", "tmdb"], fn id ->
      if value = name.ids[id] do
        String.downcase("#{type}:#{id}:#{value}")
      end
    end) || "#{type}:#{SortTitles.key_of(name.name)}:#{name.year}"
  end

  # Episode numbers, season and title from a file name: the template when it matches and a
  # season is known (from it or the folder), else the built-in patterns.
  @spec read_episode(NamingTemplate.t() | nil, String.t(), non_neg_integer() | nil) ::
          {:ok, episode()} | {:error, String.t()}
  defp read_episode(nil, base, _folder_season) do
    case Names.parse_episode(base) do
      nil ->
        {:error, "no episode number"}

      ref ->
        {
          :ok,
          %{
            season: ref.season,
            episodes: ref.episodes,
            title: ref.title,
            show: Names.parse_name(ref.before),
            templated: false
          }
        }
    end
  end

  defp read_episode(template, base, folder_season) do
    case NamingTemplate.match(template, base) do
      %{season: season} = match when season != nil or folder_season != nil ->
        {
          :ok,
          %{
            season: season || folder_season,
            episodes: match.episodes,
            title: match.episode_title,
            show: if(match.title, do: %{name: match.title, year: match.year, ids: match.ids}),
            templated: true
          }
        }

      _no_match ->
        read_episode(nil, base, folder_season)
    end
  end

  # The folder's show, else the one the file name gives; it must have a name.
  @spec pick_show(name() | nil, episode()) :: {:ok, name()} | {:error, String.t()}
  defp pick_show(folder_show, episode) do
    case folder_show || episode.show do
      nil -> {:error, "no show name"}
      show -> if String.trim(show.name) == "", do: {:error, "no show name"}, else: {:ok, show}
    end
  end

  # A name read with the template, else the built-in patterns; true when the template read it.
  @spec read_name(NamingTemplate.t() | nil, String.t()) :: {name(), boolean()}
  defp read_name(nil, text), do: {Names.parse_name(text), false}

  defp read_name(template, text) do
    case NamingTemplate.match(template, text) do
      nil ->
        {Names.parse_name(text), false}

      match ->
        {%{name: match.title, year: match.year, ids: match.ids}, true}
    end
  end

  # A season folder's number, with the template else the built-in patterns; nil if neither.
  @spec read_season(NamingTemplate.t() | nil, String.t()) :: non_neg_integer() | nil
  defp read_season(nil, folder), do: Names.parse_season_folder(folder)

  defp read_season(template, folder) do
    case NamingTemplate.match(template, folder) do
      %{season: season} when season != nil -> season
      _unmatched -> Names.parse_season_folder(folder)
    end
  end

  # The chosen name with any ids it lacks taken from the other name.
  @spec merge_ids(name(), name() | nil) :: name()
  defp merge_ids(chosen, nil), do: chosen
  defp merge_ids(chosen, other), do: %{chosen | ids: Map.merge(other.ids, chosen.ids)}

  @spec episode_key(String.t(), non_neg_integer(), non_neg_integer()) :: String.t()
  defp episode_key(show_key, season, n), do: "#{show_key}/episode:#{season}:#{n}"
end
