defmodule Thalia.MediaFixtures do
  @moduledoc """
  Libraries with items, built the way a scan builds them: media file rows for the
  given paths, organized into items by `Thalia.Scanner.Organize` and `ItemSync`.
  """

  alias Thalia.Media.{Library, LibraryRoot, MediaFile}
  alias Thalia.Repo
  alias Thalia.Scanner.{ItemSync, Organize}

  @no_templates %{
    show_folder: nil,
    season_folder: nil,
    episode: nil,
    movie_folder: nil,
    movie_file: nil
  }

  @doc """
  A library of `type` rooted at `root`, holding a file for each of `paths` (relative to
  the root). Files play for `duration_ms`.
  """
  def library_fixture(type, root, paths, duration_ms \\ 1_500_000) do
    library =
      Repo.insert!(%Library{
        name: "#{type} #{root}",
        type: type,
        roots: [%LibraryRoot{path: root}]
      })

    now = DateTime.utc_now(:second)

    files =
      for path <- paths do
        Repo.insert!(%MediaFile{
          library_id: library.id,
          path: root <> "/" <> path,
          size_bytes: 1,
          mtime: now,
          duration_ms: duration_ms,
          probed_at: now
        })
      end

    plan =
      Organize.plan(
        %{type: type, roots: [%{path: root}]},
        Enum.map(files, &%{id: &1.id, path: &1.path}),
        @no_templates
      )

    {:ok, _counts} = ItemSync.sync(library.id, plan)
    library
  end
end
