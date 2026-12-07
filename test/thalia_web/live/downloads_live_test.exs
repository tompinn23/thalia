defmodule ThaliaWeb.DownloadsLiveTest do
  @moduledoc "Asking for a download from a book's menu, and Account · Downloads following it live."
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.AudiobookFixtures

  alias Thalia.Downloads.{Download, Worker}
  alias Thalia.Media.Item
  alias Thalia.Repo

  setup :register_and_log_in_user

  test "a book's menu makes a download, which the downloads page follows", %{conn: conn} do
    audiobook_library_fixture()
    book = Repo.get_by!(Item, title: "The First Book")

    {:ok, page, _html} = live(conn, ~p"/account/downloads")
    assert has_element?(page, "#no-downloads")

    {:ok, book_view, _html} = live(conn, ~p"/books/#{book.id}")

    book_view
    |> element("#book-menu button", "Download · 64 kbps")
    |> render_click()

    assert render(book_view) =~ "Making the download"
    %Download{id: id} = Repo.get_by!(Download, item_id: book.id)

    assert has_element?(page, "#downloads-#{id}", "The First Book")
    assert has_element?(page, "#downloads-#{id}", "Waiting")
    refute has_element?(page, "#downloads-#{id} a[download]")

    Worker.make(id)
    assert has_element?(page, "#downloads-#{id} a[download][href='/api/v1/downloads/#{id}/file']")
    assert has_element?(page, "#downloads-#{id}", "64 kbps")

    page |> element("#downloads-#{id} button", "Delete") |> render_click()
    refute has_element?(page, "#downloads-#{id}")
    assert Repo.get(Download, id) == nil
  end
end
