defmodule ThaliaWeb.AudiobookLiveTest do
  @moduledoc "The audiobook pages, on a scanned audiobook library."
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.AudiobookFixtures

  alias Thalia.Media
  alias Thalia.Media.Item
  alias Thalia.Repo

  setup :register_and_log_in_user

  setup do
    library = audiobook_library_fixture()
    %{library: library, book: Repo.get_by!(Item, title: "The First Book")}
  end

  test "need a signed-in user", %{book: book} do
    conn = build_conn()
    assert {:error, {:redirect, %{to: "/users/log-in"}}} = live(conn, ~p"/books/#{book.id}")
    assert {:error, {:redirect, %{to: "/users/log-in"}}} = live(conn, ~p"/listen/#{book.id}")
  end

  test "the library shows books as square covers linking to their pages", %{
    conn: conn,
    library: library,
    book: book
  } do
    {:ok, view, _html} = live(conn, ~p"/libraries/#{library.id}")
    assert has_element?(view, "#library-items a[href='/books/#{book.id}']")
    assert has_element?(view, "#library-items a[href='/listen/#{book.id}']")
    assert has_element?(view, "#library-items .aspect-square")
    assert has_element?(view, "#sidebar .hero-book-open")
  end

  test "a book page: who wrote and reads it, its chapters, and Listen", %{conn: conn, book: book} do
    {:ok, view, _html} = live(conn, ~p"/books/#{book.id}")

    assert has_element?(view, "#book-author", "Ann Author")
    assert has_element?(view, "#book-narrator", "Ned Narrator")
    assert has_element?(view, "#book-overview", "A book about the beginning.")
    assert has_element?(view, "#book-listen[href='/listen/#{book.id}']", "Listen")
    assert has_element?(view, "#chapter-0 a[href='/listen/#{book.id}?at=0']", "The Beginning")
    assert has_element?(view, "#chapter-1", "The Ending")
    assert has_element?(view, "#book-files", "2 files · MP3")
    refute has_element?(view, "#book-progress")
  end

  test "a book part-way through offers Resume and shows where", %{
    conn: conn,
    book: book,
    user: user
  } do
    scope = Thalia.Accounts.Scope.for_user(user)
    # Under a minute in isn't a place to resume from: put it there directly.
    Repo.insert_all("watch_states", [
      %{
        user_id: user.id,
        item_id: book.id,
        position_ms: 3_500,
        played: false,
        play_count: 0,
        last_played_at: DateTime.utc_now(:second),
        updated_at: DateTime.utc_now(:second)
      }
    ])

    assert Media.get_book(scope, book.id).item.watch.position_ms == 3_500
    {:ok, view, _html} = live(conn, ~p"/books/#{book.id}")
    assert has_element?(view, "#book-listen", "Resume")
    assert has_element?(view, "#book-progress", "The Ending")
    assert has_element?(view, "#chapter-1 .text-accent", "Up next")
  end

  test "marking a book finished", %{conn: conn, book: book} do
    {:ok, view, _html} = live(conn, ~p"/books/#{book.id}")
    render_click(view, "set_watched", %{"id" => book.id, "watched" => true})
    assert render(view) =~ "Marked as finished."
    assert render(view) =~ "✓ Finished"
  end

  test "the player page carries the book for the hook", %{conn: conn, book: book} do
    {:ok, view, _html} = live(conn, ~p"/listen/#{book.id}?at=3200")

    assert has_element?(view, "#listen[phx-hook=AudiobookPlayer]")
    assert has_element?(view, "#listen-audio")
    assert has_element?(view, "#listen-chapters [data-chapter='1']", "The Ending")

    [data] =
      view
      |> render()
      |> LazyHTML.from_fragment()
      |> LazyHTML.query("#listen")
      |> LazyHTML.attribute("data-book")

    assert %{
             "itemId" => id,
             "startMs" => 3200,
             "parts" => [%{"startMs" => 0, "mimeType" => "audio/mpeg"}, %{"startMs" => start}],
             "chapters" => [%{"title" => "The Beginning"}, %{"title" => "The Ending"}]
           } = Jason.decode!(data)

    assert id == book.id
    assert_in_delta start, 3_000, 200
  end

  test "not an audiobook: a notice", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/listen/999999")
    assert has_element?(view, "#nothing-to-play")
    {:ok, view, _html} = live(conn, ~p"/books/999999")
    assert has_element?(view, "#no-book")
  end
end
