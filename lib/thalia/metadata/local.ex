defmodule Thalia.Metadata.Local do
  @moduledoc """
  The local layer: Kodi .nfo files, as Sonarr/Radarr/Kodi/Jellyfin write them:

      Show (2005)/tvshow.nfo                       <tvshow>
      Show (2005)/Season 01/season.nfo             <season>
      Show (2005)/Season 01/<episode file>.nfo     <episodedetails> (several for multi-episode files)
      Movie (1979)/<movie file>.nfo or movie.nfo   <movie>

  Also reads "URL" NFOs that only contain an IMDb or TMDB link. A missing NFO means nothing
  is known; one that exists but is too big, unreadable, or neither XML nor a link is an error.

  Artwork is the image files beside them, by the names Kodi, Sonarr, Radarr, Jellyfin and
  Plex use; `Info.images` holds their absolute paths:

      Show (2005)/poster.jpg  fanart.jpg  banner.jpg  logo.png  landscape.jpg
      Show (2005)/season01-poster.jpg  season-specials-poster.jpg  season01-fanart.jpg
      Show (2005)/Season 01/poster.jpg                    (season poster inside its folder)
      Show (2005)/Season 01/<episode file>-thumb.jpg
      Movie (1979)/poster.jpg  fanart.jpg ...  or  <movie file>-poster.jpg  <movie file>.jpg

  Names are compared case-insensitively; for one name, the first extension wins in the
  order jpg, jpeg, png, webp. A movie in a library root only gets the images named after
  its file, since the root's `poster.jpg` isn't its own.
  """

  alias Thalia.Metadata
  alias Thalia.Metadata.{Info, Nfo}

  @behaviour Metadata.Provider

  @max_nfo_bytes 1_048_576
  @id_types ["imdb", "tmdb", "tvdb"]
  @imdb_id ~r/\b(tt\d{5,})\b/
  @tmdb_url ~r/themoviedb\.org\/(?:movie|tv)\/(\d+)/

  @image_extensions ~w(.jpg .jpeg .png .webp)
  # The names of each kind of artwork in a show's or movie's own folder, best first
  @folder_names [
    {"poster", ~w(poster folder cover show movie default)},
    {"backdrop", ~w(fanart backdrop background art)},
    {"banner", ~w(banner)},
    {"logo", ~w(logo clearlogo)},
    {"thumb", ~w(landscape thumb)}
  ]

  @impl true
  def name(), do: "local"

  @impl true
  def load(config), do: {:ok, config}

  @impl true
  def show(_config, %{dir: nil}), do: {:ok, %Info{}}

  def show(_config, show) do
    with {:ok, roots} <- read(Path.join(show.dir, "tvshow.nfo"), "tvshow"),
         {:ok, images} <- images(show.dir) do
      {:ok, %{first_info(roots) | images: found(images, @folder_names)}}
    end
  end

  @impl true
  def season(_config, show, season_ref) do
    dirs = season_ref.episode_files |> Map.values() |> List.flatten() |> Enum.map(&Path.dirname/1)

    with {:ok, season} <- season_info(season_ref),
         {:ok, show_images} <- images(show.dir),
         {:ok, season_images} <- images(season_ref.dir),
         {:ok, episode_images} <- images_by_dir(Enum.uniq(dirs)),
         {:ok, episodes} <- episodes(season_ref, episode_images) do
      art = season_art(show_images, season_images, season_ref.number)
      {:ok, %{season: %{season | images: art}, episodes: episodes}}
    end
  end

  # season01-poster.jpg and the like in the show's folder, then the season folder's own
  # poster.jpg, fanart.jpg and banner.jpg
  defp season_art(show_images, season_images, number) do
    n = if number == 0, do: "-specials", else: String.pad_leading("#{number}", 2, "0")

    named = [
      {"poster", ["season#{n}-poster", "season#{n}"]},
      {"backdrop", ["season#{n}-fanart"]},
      {"banner", ["season#{n}-banner"]},
      {"thumb", ["season#{n}-landscape", "season#{n}-thumb"]}
    ]

    own = Enum.filter(@folder_names, fn {kind, _names} -> kind in ~w(poster backdrop banner) end)
    Map.merge(found(season_images, own), found(show_images, named))
  end

  @impl true
  def movie(_config, movie) do
    with {:ok, info} <- movie_nfo(movie),
         {:ok, art} <- movie_art(movie) do
      {:ok, %{info | images: art}}
    end
  end

  # <file>-poster.jpg, <file>.jpg, <file>-fanart.jpg and the like beside its first file, then
  # the folder's poster.jpg, fanart.jpg ... when the folder is the movie's own
  defp movie_art(%{files: []}), do: {:ok, %{}}

  defp movie_art(%{files: [file | _]} = movie) do
    base = Path.basename(Path.rootname(file))

    names =
      for {kind, folder_names} <- @folder_names do
        {kind,
         ["#{base}-#{kind}"] ++
           if(kind == "poster", do: [base], else: []) ++
           if(kind == "backdrop", do: ["#{base}-fanart"], else: []) ++
           if(movie.dir, do: folder_names, else: [])}
      end

    with {:ok, images} <- images(Path.dirname(file)) do
      {:ok, found(images, names)}
    end
  end

  defp movie_nfo(movie) do
    nfos = Enum.map(movie.files, &sibling_nfo/1)
    nfos = if movie.dir, do: nfos ++ [Path.join(movie.dir, "movie.nfo")], else: nfos

    # The first NFO that has a <movie>: a file's own, then the folder's
    Enum.reduce_while(nfos, {:ok, %Info{}}, fn nfo, none ->
      case read(nfo, "movie") do
        {:ok, []} -> {:cont, none}
        {:ok, roots} -> {:halt, {:ok, first_info(roots)}}
        {:error, _} = error -> {:halt, error}
      end
    end)
  end

  defp season_info(%{dir: nil}), do: {:ok, %Info{}}

  defp season_info(season_ref) do
    with {:ok, roots} <- read(Path.join(season_ref.dir, "season.nfo"), "season") do
      {:ok, first_info(roots)}
    end
  end

  @spec episodes(Metadata.Provider.season_ref(), %{String.t() => %{String.t() => String.t()}}) ::
          {:ok, %{non_neg_integer() => Info.t()}} | {:error, String.t()}
  defp episodes(season_ref, images_by_dir) do
    # The first episode each file covers: an NFO that doesn't say which episode it
    # describes describes that one, not every episode of a multi-episode file.
    first_episode =
      for {number, files} <- season_ref.episode_files, file <- files, reduce: %{} do
        acc -> Map.update(acc, file, number, &min(&1, number))
      end

    Enum.reduce_while(season_ref.episode_files, {:ok, %{}}, fn {number, files}, {:ok, found} ->
      thumb = episode_thumb(files, images_by_dir)

      case episode_info(number, files, first_episode) do
        {:ok, nil} when thumb == nil ->
          {:cont, {:ok, found}}

        {:ok, nil} ->
          {:cont, {:ok, Map.put(found, number, %Info{images: %{"thumb" => thumb}})}}

        {:ok, info} when thumb == nil ->
          {:cont, {:ok, Map.put(found, number, info)}}

        {:ok, info} ->
          {:cont, {:ok, Map.put(found, number, %{info | images: %{"thumb" => thumb}})}}

        {:error, _} = error ->
          {:halt, error}
      end
    end)
  end

  # <file>-thumb.jpg or <file>.jpg beside one of the episode's files
  defp episode_thumb(files, images_by_dir) do
    Enum.find_value(files, fn file ->
      base = Path.basename(Path.rootname(file))
      first(Map.fetch!(images_by_dir, Path.dirname(file)), ["#{base}-thumb", base])
    end)
  end

  # The first <episodedetails> in the episode's files' NFOs that describes episode `number`
  defp episode_info(number, files, first_episode) do
    Enum.reduce_while(files, {:ok, nil}, fn file, none ->
      with {:ok, roots} <- read(sibling_nfo(file), "episodedetails"),
           %{} = root <- Enum.find(roots, &describes?(&1, number, first_episode[file])) do
        {:halt, {:ok, info(root)}}
      else
        nil -> {:cont, none}
        {:error, _} = error -> {:halt, error}
      end
    end)
  end

  # A multi-episode file's NFO has one <episodedetails> per episode: match by number
  defp describes?(root, number, first_episode) do
    case integer(child_value(root, "episode")) do
      nil -> number == first_episode
      episode -> episode == number
    end
  end

  defp first_info([]), do: %Info{}
  defp first_info([root | _]), do: info(root)

  @spec info(Nfo.element()) :: Info.t()
  defp info(root) do
    %Info{
      title: child_value(root, "title"),
      overview: child_value(root, "plot") || child_value(root, "outline"),
      genres: child_values(root, "genre"),
      rating: rating(root),
      air_date: air_date(root),
      network: child_value(root, "studio"),
      ids: ids(root)
    }
  end

  # <uniqueid type="imdb">, then <imdbid>/<tmdbid>/<tvdbid>, then a legacy <id>tt...</id>
  defp ids(root) do
    unique =
      for uid <- children(root, "uniqueid"),
          type = String.downcase(Map.get(uid.attrs, "type", "")),
          type in @id_types and uid.text != "",
          reduce: %{} do
        acc -> Map.put_new(acc, type, uid.text)
      end

    explicit =
      for type <- @id_types, id = child_value(root, type <> "id"), into: %{}, do: {type, id}

    legacy =
      case child_value(root, "id") do
        "tt" <> _ = id -> %{"imdb" => id}
        _ -> %{}
      end

    legacy |> Map.merge(explicit) |> Map.merge(unique)
  end

  # <premiered>, <aired> or <releasedate> (a date, maybe followed by a time), else <year>
  defp air_date(root) do
    case child_value(root, "premiered") || child_value(root, "aired") ||
           child_value(root, "releasedate") do
      nil ->
        case integer(child_value(root, "year")) do
          year when year in 1000..9999 -> Date.new!(year, 1, 1)
          _ -> nil
        end

      date ->
        case Date.from_iso8601(String.slice(date, 0, 10)) do
          {:ok, date} -> date
          {:error, _} -> nil
        end
    end
  end

  # <ratings><rating default="true"><value> (Kodi 17+), else a plain <rating>
  defp rating(root) do
    Enum.find_value(children(root, "ratings"), &default_rating/1) ||
      case Enum.find(children(root, "rating"), &(children(&1, "value") == [])) do
        nil -> nil
        plain -> decimal(plain.text)
      end
  end

  defp default_rating(ratings) do
    all = children(ratings, "rating")

    case Enum.find(all, &(&1.attrs["default"] == "true")) || List.first(all) do
      nil -> nil
      pick -> decimal(child_value(pick, "value"))
    end
  end

  defp integer(nil), do: nil

  defp integer(text) do
    case Integer.parse(text) do
      {value, ""} -> value
      _ -> nil
    end
  end

  defp decimal(nil), do: nil

  defp decimal(text) do
    case Float.parse(text) do
      {value, ""} -> value
      _ -> nil
    end
  end

  # The root elements named `root` in the NFO at `path`. Raw file calls, made from this
  # process: File.stat/File.read are calls to the VM's one file server, so reading NFOs off
  # a slow network share held up every other file operation in the app.
  @spec read(String.t(), String.t()) :: {:ok, [Nfo.element()]} | {:error, String.t()}
  defp read(path, root) do
    case :file.read_file_info(path, [:raw]) do
      {:error, :enoent} ->
        {:ok, []}

      {:error, reason} ->
        {:error, "#{path}: #{:file.format_error(reason)}"}

      {:ok, info} ->
        read(path, root, File.Stat.from_record(info).size)
    end
  end

  defp read(path, _root, size) when size > @max_nfo_bytes do
    {:error, "#{path}: #{size} bytes, over the #{@max_nfo_bytes} byte limit for an NFO"}
  end

  defp read(path, root, _size) do
    case :file.read_file(path, [:raw]) do
      {:ok, text} -> roots(path, text, root)
      {:error, reason} -> {:error, "#{path}: #{:file.format_error(reason)}"}
    end
  end

  defp roots(path, text, root) do
    parsed =
      with {:ok, elements} <- Nfo.parse(text),
           do: {:ok, Enum.filter(elements, &(&1.name == root))}

    case {parsed, url_root(text, root)} do
      {{:ok, [_ | _] = found}, _} -> {:ok, found}
      {_, %{} = link} -> {:ok, [link]}
      {{:error, reason}, nil} -> {:error, "#{path}: #{reason}, and no IMDb/TMDB link"}
      {{:ok, []}, nil} -> {:ok, []}
    end
  end

  # A "URL" NFO: just an IMDb or TMDB link, as an element holding <imdbid>/<tmdbid>
  defp url_root(text, root) do
    ids =
      Enum.flat_map([{"imdbid", @imdb_id}, {"tmdbid", @tmdb_url}], fn {name, pattern} ->
        case Regex.run(pattern, text, capture: :all_but_first) do
          [id] -> [%{name: name, attrs: %{}, text: id, children: []}]
          nil -> []
        end
      end)

    if ids != [], do: %{name: root, attrs: %{}, text: "", children: ids}
  end

  defp sibling_nfo(file), do: Path.rootname(file) <> ".nfo"

  # The images in `dir`: lower-case name without extension => path. A raw listing, made
  # from this process (see read/2).
  @spec images(String.t() | nil) :: {:ok, %{String.t() => String.t()}} | {:error, String.t()}
  defp images(nil), do: {:ok, %{}}

  defp images(dir) do
    case :prim_file.list_dir(dir) do
      {:ok, names} ->
        images =
          names
          |> Enum.map(&IO.chardata_to_string/1)
          |> Enum.filter(&(image_rank(&1) != nil))
          |> Enum.sort_by(&image_rank/1)
          |> Enum.reduce(%{}, fn name, acc ->
            Map.put_new(acc, String.downcase(Path.rootname(name)), Path.join(dir, name))
          end)

        {:ok, images}

      {:error, :enoent} ->
        {:ok, %{}}

      {:error, reason} ->
        {:error, "#{dir}: #{:file.format_error(reason)}"}
    end
  end

  defp image_rank(name),
    do: Enum.find_index(@image_extensions, &(&1 == String.downcase(Path.extname(name))))

  defp images_by_dir(dirs) do
    Enum.reduce_while(dirs, {:ok, %{}}, fn dir, {:ok, acc} ->
      case images(dir) do
        {:ok, images} -> {:cont, {:ok, Map.put(acc, dir, images)}}
        {:error, _} = error -> {:halt, error}
      end
    end)
  end

  # kind => path for each `{kind, names}` with an image by one of its names
  defp found(images, names_by_kind) do
    for {kind, names} <- names_by_kind, path = first(images, names), into: %{}, do: {kind, path}
  end

  # The first of `names` there is an image of
  defp first(images, names), do: Enum.find_value(names, &Map.get(images, String.downcase(&1)))

  @spec children(Nfo.element(), String.t()) :: [Nfo.element()]
  defp children(root, name), do: Enum.filter(root.children, &(&1.name == name))

  @spec child_values(Nfo.element(), String.t()) :: [String.t()]
  defp child_values(root, child) do
    root |> children(child) |> Enum.map(& &1.text) |> Enum.reject(&(&1 == ""))
  end

  @spec child_value(Nfo.element(), String.t()) :: String.t() | nil
  defp child_value(root, child) do
    case Enum.find(root.children, &(&1.name == child)) do
      %{text: text} when text != "" -> text
      _ -> nil
    end
  end
end
