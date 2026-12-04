defmodule Thalia.Metadata.Fanart do
  @moduledoc """
  fanart.tv: artwork only, chiefly the logos Radarr never has. A movie is looked up by the
  TMDB or IMDb id, a show by the TVDB id, which local NFOs, Sonarr or Radarr found first, so
  put it after them in the chain. Seasons and episodes get nothing.

  For each kind, the image picked is English first, then one without text, then any other
  language; the most liked among them.
  """

  alias Thalia.Metadata.Info

  @behaviour Thalia.Metadata.Provider

  @base_url "https://webservice.fanart.tv/v3.2"
  # The Matrix: always there, so a 200 for it proves the key works
  @test_movie "603"

  # Our kinds, by fanart.tv's fields, best first
  @movie_fields [
    {"logo", ~w(hdmovielogo movielogo)},
    {"poster", ~w(movieposter)},
    {"backdrop", ~w(moviebackground)},
    {"banner", ~w(moviebanner)},
    {"thumb", ~w(moviethumb)}
  ]
  @show_fields [
    {"logo", ~w(hdtvlogo clearlogo)},
    {"poster", ~w(tvposter)},
    {"backdrop", ~w(showbackground)},
    {"banner", ~w(tvbanner)},
    {"thumb", ~w(tvthumb)}
  ]

  @impl true
  def name(), do: "fanart"

  @impl true
  def load(config) do
    with {:ok, _found} <- get(config, "movies", @test_movie), do: {:ok, config}
  end

  @impl true
  def show(config, show) do
    case show.ids["tvdb"] do
      nil -> {:ok, %Info{}}
      tvdb_id -> info(config, "tv", tvdb_id, @show_fields)
    end
  end

  @impl true
  def season(_config, _show, _season_ref), do: {:ok, %{season: %Info{}, episodes: %{}}}

  @impl true
  def movie(config, movie) do
    case movie.ids["tmdb"] || movie.ids["imdb"] do
      nil -> {:ok, %Info{}}
      id -> info(config, "movies", id, @movie_fields)
    end
  end

  defp info(config, type, id, fields) do
    case get(config, type, id) do
      {:ok, nil} -> {:ok, %Info{}}
      {:ok, found} -> {:ok, %Info{images: images(found, fields)}}
      {:error, _} = error -> error
    end
  end

  @spec images(map(), [{String.t(), [String.t()]}]) :: %{String.t() => String.t()}
  defp images(found, fields) do
    for {kind, names} <- fields,
        url = Enum.find_value(names, &best(found[&1])),
        into: %{},
        do: {kind, url}
  end

  defp best(images) when is_list(images) do
    images
    |> Enum.filter(&match?(%{"url" => "http" <> _}, &1))
    |> Enum.sort_by(&{language_rank(&1["lang"]), -likes(&1["likes"])})
    |> Enum.find_value(& &1["url"])
  end

  defp best(_none), do: nil

  # "00" or blank: no text in the image
  defp language_rank("en"), do: 0
  defp language_rank(lang) when lang in [nil, "", "00"], do: 1
  defp language_rank(_other), do: 2

  defp likes(likes) when is_integer(likes), do: likes

  defp likes(likes) when is_binary(likes) do
    case Integer.parse(likes) do
      {count, ""} -> count
      _ -> 0
    end
  end

  defp likes(_none), do: 0

  # The decoded JSON for one movie or show; nil when fanart.tv has none. Req retries
  # transient failures, with warnings. The key is left out of error messages.
  @spec get(map(), String.t(), String.t()) :: {:ok, map() | nil} | {:error, String.t()}
  defp get(config, type, id) do
    url = "#{@base_url}/#{type}/#{URI.encode_www_form(id)}"

    case Req.get(url, params: [api_key: config.key]) do
      {:ok, %Req.Response{status: 200, body: %{} = body}} ->
        {:ok, body}

      {:ok, %Req.Response{status: 404}} ->
        {:ok, nil}

      {:ok, %Req.Response{status: status, body: body}} when status in [401, 403] ->
        {:error, "GET #{url}: HTTP #{status}, check the API key: #{inspect(body)}"}

      {:ok, %Req.Response{status: status, body: body}} ->
        {:error, "GET #{url}: HTTP #{status}: #{String.slice(inspect(body), 0, 200)}"}

      {:error, exception} ->
        {:error, "GET #{url}: #{Exception.message(exception)}"}
    end
  end
end
