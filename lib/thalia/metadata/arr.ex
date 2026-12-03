defmodule Thalia.Metadata.Arr do
  @moduledoc """
  What Sonarr and Radarr have in common: the v3 API with an `X-Api-Key` header, one request
  listing everything they manage, and those items matched to ours by id, folder name, or
  title and year. Folders match by name only, since the mount point usually differs:
  Sonarr's `/tv/Firefly` is our `E:/TV/Firefly`.
  """

  alias Thalia.Metadata.Provider

  @id_types ["tvdb", "imdb", "tmdb"]
  @image_kinds %{
    "poster" => "poster",
    "fanart" => "backdrop",
    "banner" => "banner",
    "clearlogo" => "logo",
    "screenshot" => "thumb"
  }

  @typedoc "A Sonarr's or Radarr's URL (with any URL base, e.g. `/sonarr`) and API key."
  @type config :: %{url: String.t(), key: String.t()}

  @typedoc "Items by match key: `tvdb:78874`, `folder:firefly`, `title:firefly:2002`, `title:firefly:`."
  @type index(item) :: %{String.t() => item}

  @doc "The decoded JSON at `path` under `/api/v3`. Req retries transient failures, with warnings."
  @spec get(config(), String.t(), keyword()) :: {:ok, term()} | {:error, String.t()}
  def get(config, path, params \\ []) do
    url = String.trim_trailing(config.url, "/") <> "/api/v3" <> path

    case Req.get(url, headers: [{"x-api-key", config.key}], params: params) do
      {:ok, %Req.Response{status: 200, body: body}} ->
        {:ok, body}

      {:ok, %Req.Response{status: status, body: body}} when status in [401, 403] ->
        {:error,
         "GET #{url} #{inspect(params)}: HTTP #{status}, check the API key: #{inspect(body)}"}

      {:ok, %Req.Response{status: status, body: body}} ->
        {:error, "GET #{url} #{inspect(params)}: HTTP #{status}: #{inspect(body)}"}

      {:error, exception} ->
        {:error, "GET #{url} #{inspect(params)}: #{Exception.message(exception)}"}
    end
  end

  @doc "`items` (Sonarr series or Radarr movies, as JSON) as `entry` gives them, by match key."
  @spec index([map()], (map() -> item)) :: index(item) when item: term()
  def index(items, entry) do
    Enum.reduce(items, %{}, fn item, index ->
      value = entry.(item)
      item |> keys() |> Enum.reduce(index, &Map.put_new(&2, &1, value))
    end)
  end

  @doc "The best match for one of our shows or movies: a shared id, then its folder's name, then title (and year)."
  @spec find(index(item), Provider.show() | Provider.movie()) :: item | nil when item: term()
  def find(index, ours) do
    id_keys = for type <- @id_types, id = ours.ids[type], do: "#{type}:#{id}"

    folder_keys =
      if ours.dir, do: ["folder:" <> String.downcase(Path.basename(ours.dir))], else: []

    title_keys =
      case normalize(ours.title) do
        nil -> []
        title -> ["title:#{title}:#{ours.year}"]
      end

    Enum.find_value(id_keys ++ folder_keys ++ title_keys, &index[&1])
  end

  defp keys(item) do
    ids = for {type, id} <- ids(item), do: "#{type}:#{id}"

    folder =
      case folder_name(item["path"]) do
        nil -> []
        name -> ["folder:" <> String.downcase(name)]
      end

    titles =
      case normalize(item["title"]) do
        nil ->
          []

        title ->
          [
            "title:#{title}:#{if item["year"] in [nil, 0], do: "", else: item["year"]}",
            "title:#{title}:"
          ]
      end

    ids ++ folder ++ titles
  end

  @doc "Its `tvdbId`/`imdbId`/`tmdbId`; 0 or empty means unknown."
  @spec ids(map()) :: %{String.t() => String.t()}
  def ids(item) do
    for type <- @id_types, id = id(item["#{type}Id"]), into: %{}, do: {type, id}
  end

  defp id(id) when id in [nil, 0, ""], do: nil
  defp id(id) when is_integer(id), do: Integer.to_string(id)
  defp id(id) when is_binary(id), do: id

  @doc """
  Artwork by our kind. Uses each image's `remoteUrl` (the public CDN), never the local
  `/MediaCover` url, which would need the API key.
  """
  @spec images([map()] | nil) :: %{String.t() => String.t()}
  def images(nil), do: %{}

  def images(images) do
    for %{"coverType" => type, "remoteUrl" => "http" <> _ = url} <- images,
        kind = @image_kinds[String.downcase(type)],
        reduce: %{} do
      acc -> Map.put_new(acc, kind, url)
    end
  end

  @doc "`{\"votes\": 1200, \"value\": 8.4}` as 8.4; nil when nobody voted."
  @spec rating(map() | nil) :: float() | nil
  def rating(%{"value" => value} = ratings) when is_number(value) and value > 0 do
    if ratings["votes"] == 0, do: nil, else: value * 1.0
  end

  def rating(_ratings), do: nil

  @doc "`2005-03-26T00:00:00Z` or `2005-03-26` as a date."
  @spec date(String.t() | nil) :: Date.t() | nil
  def date(nil), do: nil

  def date(text) do
    case Date.from_iso8601(String.slice(text, 0, 10)) do
      {:ok, date} -> date
      {:error, _} -> nil
    end
  end

  @doc "The trimmed string at `key`; nil when missing or blank."
  @spec text(map(), String.t()) :: String.t() | nil
  def text(map, key) do
    case map[key] do
      nil ->
        nil

      value when is_binary(value) ->
        case String.trim(value) do
          "" -> nil
          trimmed -> trimmed
        end
    end
  end

  @doc "A list of genre names, blanks dropped."
  @spec names([String.t()] | nil) :: [String.t()]
  def names(nil), do: []

  def names(names) do
    names |> Enum.map(&String.trim/1) |> Enum.reject(&(&1 == ""))
  end

  # The last segment of a path written by another machine, with either separator
  defp folder_name(nil), do: nil
  defp folder_name(path), do: path |> String.split(["/", "\\"], trim: true) |> List.last()

  defp normalize(nil), do: nil

  defp normalize(title) do
    case title
         |> String.downcase()
         |> String.replace("&", "and")
         |> String.replace(~r/[^\p{L}\p{N}]+/u, "") do
      "" -> nil
      normalized -> normalized
    end
  end
end
