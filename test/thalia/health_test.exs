defmodule Thalia.HealthTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures
  import Thalia.MediaFixtures

  alias Thalia.Health
  alias Thalia.Media.{Item, MediaFile}
  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Trickplay.Failure

  # The fixture's files are in the database only: none is on disk.
  setup do
    library =
      library_fixture(:movies, "E:/Movies", [
        "Alien (1979)/Alien (1979).mkv",
        "Aliens (1986)/Aliens (1986).mkv",
        "Heat (1995)/Heat (1995).mkv"
      ])

    %{library: library, scope: user_scope_fixture()}
  end

  defp titles(scope, library, category) do
    page = Health.list_problems(scope, library.id, category)
    Enum.map(page.items, & &1.title)
  end

  test "a library's problems, by kind", %{library: library, scope: scope} do
    alien = Repo.get_by!(Item, title: "Alien")
    aliens = Repo.get_by!(Item, title: "Aliens")
    heat = Repo.get_by!(Item, title: "Heat")

    # Alien is matched and has a poster; Aliens' metadata says it's the same film.
    Repo.insert!(%ItemMetadata{
      item_id: alien.id,
      tmdb_id: "348",
      images: %{"poster" => "https://example.test/alien.jpg"},
      fetched_at: DateTime.utc_now(:second)
    })

    Repo.insert!(%ItemMetadata{
      item_id: aliens.id,
      tmdb_id: "348",
      fetched_at: DateTime.utc_now(:second)
    })

    heat_file = Repo.get_by!(MediaFile, path: "E:/Movies/Heat (1995)/Heat (1995).mkv")
    heat_file |> Ecto.Changeset.change(probe_error: "Invalid data found") |> Repo.update!()

    Repo.insert!(%Failure{
      file_id: heat_file.id,
      size_bytes: heat_file.size_bytes,
      mtime: heat_file.mtime,
      message: "ffmpeg gave up",
      failed_at: DateTime.utc_now(:second)
    })

    assert titles(scope, library, :unmatched) == ["Heat"]
    assert titles(scope, library, :no_artwork) == ["Aliens", "Heat"]

    assert [%{item_id: id1, detail: "tmdb 348"}, %{item_id: id2}] =
             Health.list_problems(scope, library.id, :duplicates).items

    assert [id1, id2] == [alien.id, aliens.id]

    assert [%{item_id: item_id, subtitle: "Heat (1995).mkv", detail: "Invalid data found"}] =
             Health.list_problems(scope, library.id, :probe_failed).items

    assert item_id == heat.id
    assert titles(scope, library, :trickplay_failed) == ["Heat"]
    assert length(titles(scope, library, :missing_files)) == 3

    # The file changed since ffmpeg failed on it: the failure no longer counts.
    heat_file |> Ecto.Changeset.change(size_bytes: 2) |> Repo.update!()
    assert titles(scope, library, :trickplay_failed) == []

    assert [%{library_id: library_id, counts: counts}] = Health.summaries(scope)
    assert library_id == library.id

    assert counts == %{
             unmatched: 1,
             missing_files: 3,
             no_artwork: 2,
             duplicates: 2,
             probe_failed: 1,
             trickplay_failed: 0
           }

    page = Health.list_problems(scope, library.id, :missing_files, limit: 1, offset: 1)
    assert %{total: 3, limit: 1, offset: 1, items: [_one]} = page
  end
end
