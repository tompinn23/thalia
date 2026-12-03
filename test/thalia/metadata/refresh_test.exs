defmodule Thalia.Metadata.RefreshTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures

  alias Thalia.Accounts.Scope
  alias Thalia.Media.{Item, ItemQuery}
  alias Thalia.Metadata.{ItemMetadata, Refresh}

  @sample "test/fixtures/media/sample.mkv"

  defp copy!(path) do
    File.mkdir_p!(Path.dirname(path))
    File.cp!(@sample, path)
  end

  # Scans run in the app-wide scanner: wait for it, so its writes end inside this test.
  defp scan!(scope, attrs) do
    Thalia.Libraries.subscribe_scans()
    {:ok, library} = Thalia.Libraries.create_library(scope, attrs)
    {:ok, _scan} = Thalia.Libraries.start_scan(scope, library.id)
    library_id = library.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 10_000
    library
  end

  defp loaded(user, type) do
    from([item: i] in ItemQuery.items(user.id), where: i.type == ^type)
    |> ItemQuery.all(user.id)
  end

  @tag :tmp_dir
  test "a scan fills shows, seasons and episodes from their NFOs", %{tmp_dir: dir} do
    user = admin_fixture()
    scope = Scope.for_user(user)
    show_dir = Path.join(dir, "Firefly (2002)")
    episode = Path.join(show_dir, "Season 01/Firefly - S01E01 - Serenity.mkv")
    copy!(episode)

    File.write!(Path.join(show_dir, "tvshow.nfo"), """
    <tvshow><title>Firefly</title><plot>Space western.</plot><genre>Drama</genre>
    <uniqueid type="tvdb">78874</uniqueid><studio>FOX</studio></tvshow>
    """)

    File.write!(Path.rootname(episode) <> ".nfo", """
    <episodedetails><title>Serenity (pilot)</title><aired>2002-12-20</aired></episodedetails>
    """)

    library = scan!(scope, %{"name" => "TV", "type" => "shows", "roots" => [dir]})

    assert [show] = loaded(user, :show)

    assert %{overview: "Space western.", genres: ["Drama"], network: "FOX", tvdb_id: "78874"} =
             show

    assert [%{title: "Serenity (pilot)", air_date: ~D[2002-12-20]}] = loaded(user, :episode)

    metadata = Repo.get!(ItemMetadata, show.id)
    assert metadata.sources == ["Local .nfo files"]

    # Everything was refreshed by the same chain just now
    seasons = Repo.aggregate(from(i in Item, where: i.type == :season), :count)
    assert seasons == 1
    assert %{shows: 0, movies: 0, fresh: 1, failures: []} = Refresh.refresh(library.id)
  end

  @tag :tmp_dir
  test "an admin's refresh redoes fresh items, picking up new artwork", %{tmp_dir: dir} do
    user = admin_fixture()
    scope = Scope.for_user(user)
    movie = Path.join(dir, "Alien (1979)/Alien (1979).mkv")
    copy!(movie)
    library = scan!(scope, %{"name" => "Movies", "type" => "movies", "roots" => [dir]})
    assert [%{images: []}] = loaded(user, :movie)

    poster = Path.join(Path.dirname(movie), "poster.jpg")
    File.cp!("test/support/fixtures/images/680x1000.jpg", poster)

    # Fresh: the scan's own refresh leaves it alone
    assert %{movies: 0, fresh: 1} = Refresh.refresh(library.id)

    Thalia.Metadata.Refresher.subscribe()
    assert :ok = Thalia.Metadata.refresh_library(scope, library.id)
    library_id = library.id
    assert_receive {:metadata_refresh, ^library_id, {:done, %{movies: 1}}}, 5_000

    assert [%{images: [:poster]} = item] = loaded(user, :movie)
    assert %{"poster" => ^poster} = Repo.get!(ItemMetadata, item.id).images
    assert Thalia.Metadata.refresh_library(scope, -1) == {:error, :not_found}
  end
end
