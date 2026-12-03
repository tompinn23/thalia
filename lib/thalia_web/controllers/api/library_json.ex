defmodule ThaliaWeb.API.LibraryJSON do
  @moduledoc "`Thalia.Media.Library` as the API's `Library`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Media.Library

  def index(%{libraries: libraries}), do: Enum.map(libraries, &data/1)
  def show(%{library: library}), do: data(library)
  def filters(%{filters: filters}), do: %{genres: filters.genres, years: filters.years}

  def data(%Library{} = library) do
    %{
      id: library.id,
      name: library.name,
      type: enum(library.type),
      roots: Enum.map(library.roots, &%{id: &1.id, path: &1.path}),
      createdAt: datetime(library.created_at),
      naming: naming(library.naming),
      scanIntervalMinutes: library.scan_interval_minutes,
      autoTrickplay: library.auto_trickplay
    }
  end

  defp naming(nil), do: nil

  defp naming(naming) do
    %{
      showFolder: naming.show_folder,
      seasonFolder: naming.season_folder,
      episode: naming.episode,
      movieFolder: naming.movie_folder,
      movieFile: naming.movie_file
    }
  end
end
