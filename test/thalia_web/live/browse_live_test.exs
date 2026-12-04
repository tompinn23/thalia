defmodule ThaliaWeb.BrowseLiveTest do
  @moduledoc """
  The browsing pages: their empty and not-found states, and a scanned library's
  items showing up on them.
  """
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.MediaFixtures

  alias Thalia.Media.Item

  setup :register_and_log_in_user

  test "the browsing pages need a signed-in user", %{} do
    conn = build_conn()
    assert {:error, {:redirect, %{to: "/users/log-in"}}} = live(conn, ~p"/")
    assert {:error, {:redirect, %{to: "/users/log-in"}}} = live(conn, ~p"/libraries/1")
  end

  test "home says there are no libraries yet", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/")
    assert has_element?(view, "#no-libraries")
    assert has_element?(view, "#sidebar")
    assert has_element?(view, "#nav-search")
  end

  test "the sidebar search goes to the search page", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/")

    assert {:error, {:live_redirect, %{to: "/search?q=alien"}}} =
             view |> form("#nav-search", %{q: " alien "}) |> render_submit()
  end

  test "pages for things that don't exist say so", %{conn: conn} do
    for {path, id} <- [
          {~p"/libraries/1", "#no-library"},
          {~p"/movies/1", "#no-movie"},
          {~p"/shows/1", "#no-show"},
          {~p"/watch/1", "#nothing-to-play"},
          {~p"/play/1", "#cant-play"},
          {~p"/libraries/oops", "#no-library"}
        ] do
      {:ok, view, _html} = live(conn, path)
      assert has_element?(view, id), "expected #{id} on #{path}"
    end
  end

  test "a movie page shows its ratings, trailer, and cast and crew", %{conn: conn} do
    library_fixture(:movies, "E:/Movies", ["Alien (1979)/Alien (1979).mkv"])
    movie = Thalia.Repo.get_by!(Item, type: :movie)

    Thalia.Repo.insert!(%Thalia.Metadata.ItemMetadata{
      item_id: movie.id,
      network: "20th Century Fox",
      content_rating: "R",
      trailer_url: "https://www.youtube.com/watch?v=x",
      ratings: [
        %Thalia.Metadata.Rating{source: :imdb, value: 8.5, votes: 900_000},
        %Thalia.Metadata.Rating{source: :rotten_tomatoes, value: 93.0}
      ],
      people: [
        %Thalia.Metadata.Person{name: "Ridley Scott", kind: :director, role: "Director"},
        %Thalia.Metadata.Person{
          name: "Sigourney Weaver",
          kind: :actor,
          role: "Ripley",
          image: "https://image.example/weaver.jpg"
        }
      ],
      fetched_at: DateTime.utc_now(:second)
    })

    {:ok, view, _html} = live(conn, ~p"/movies/#{movie.id}")
    assert has_element?(view, "#movie-hero-content-rating")
    assert has_element?(view, "#movie-hero-rating-imdb")
    assert has_element?(view, "#movie-hero-rating-rotten-tomatoes")
    assert has_element?(view, "#movie-hero-trailer[href='https://www.youtube.com/watch?v=x']")
    assert has_element?(view, "#movie-credits-facts")
    # The headshot's URL names the person's place in the whole list
    assert has_element?(
             view,
             "#movie-credits-cast-1 img[src='/media/items/#{movie.id}/people/1/image?width=112']"
           )
  end

  test "a scanned library shows on home, library, show and watch pages", %{conn: conn} do
    library =
      library_fixture(:shows, "E:/TV", [
        "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
        "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv"
      ])

    show = Thalia.Repo.get_by!(Item, type: :show)
    first = Thalia.Repo.get_by!(Item, type: :episode, episode_number: 1)
    second = Thalia.Repo.get_by!(Item, type: :episode, episode_number: 2)

    {:ok, view, _html} = live(conn, ~p"/")
    assert has_element?(view, "#library-row-#{library.id}")

    {:ok, view, _html} = live(conn, ~p"/libraries/#{library.id}")
    assert has_element?(view, "#library-items a[href='/shows/#{show.id}']")

    {:ok, view, _html} = live(conn, ~p"/shows/#{show.id}")
    assert has_element?(view, "#play-next")
    assert has_element?(view, "#episode-#{first.id}")
    assert has_element?(view, "#episode-#{second.id}")

    {:ok, view, _html} = live(conn, ~p"/watch/#{first.id}")
    assert has_element?(view, "#player[data-next-label]")
    assert {:error, {:live_redirect, %{to: to}}} = render_hook(view, "next", %{})
    assert to == "/watch/#{second.id}"
  end

  describe "search" do
    test "typing patches the URL", %{conn: conn} do
      {:ok, view, _html} = live(conn, ~p"/search")
      view |> form("#search-form", %{q: "alien"}) |> render_change()
      assert_patch(view, ~p"/search?q=alien")
      assert has_element?(view, "#search-results")
    end
  end
end
