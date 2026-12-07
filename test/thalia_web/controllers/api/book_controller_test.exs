defmodule ThaliaWeb.API.BookControllerTest do
  @moduledoc "Audiobooks over the API, from a real scan, checked against priv/openapi.yaml."
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AudiobookFixtures

  alias Thalia.Media.Item
  alias Thalia.Repo

  setup :register_and_log_in_user

  setup do
    %{library: audiobook_library_fixture()}
  end

  test "a library lists its books with author and narrator", %{conn: conn, library: library} do
    body = conn |> get("/api/v1/libraries/#{library.id}/items") |> json_response(200)
    assert_schema(body, "ItemPage")

    assert %{"type" => "audiobook", "author" => "Ann Author", "narrator" => "Ned Narrator"} =
             Enum.find(body["items"], &(&1["title"] == "The First Book"))

    assert %{"type" => "audiobooks"} =
             conn |> get("/api/v1/libraries/#{library.id}") |> json_response(200)
  end

  test "GET /items/:id/book: parts in order, chapters on the book's timeline", %{conn: conn} do
    book = Repo.get_by!(Item, title: "The First Book")
    body = conn |> get("/api/v1/items/#{book.id}/book") |> json_response(200)
    assert_schema(body, "Book")

    assert %{
             "item" => %{"id" => id},
             "parts" => [
               %{
                 "index" => 0,
                 "title" => "The Beginning",
                 "startMs" => 0,
                 "mimeType" => "audio/mpeg"
               },
               %{"index" => 1, "title" => "The Ending"}
             ],
             "chapters" => [%{"part" => 0}, %{"part" => 1}]
           } = body

    assert id == book.id

    second = Repo.get_by!(Item, title: "Second")
    body = conn |> get("/api/v1/items/#{second.id}/book") |> json_response(200)
    assert_schema(body, "Book")
    assert [%{"mimeType" => ~s(audio/mp4; codecs="mp4a.40.2")}] = body["parts"]
  end

  test "GET /items/:id/book is 404 for anything else", %{conn: conn} do
    assert conn
           |> get("/api/v1/items/999999/book")
           |> json_response(404)
           |> assert_schema("Error")
  end

  test "a book's cover art is served", %{conn: conn} do
    second = Repo.get_by!(Item, title: "Second")
    conn = get(conn, "/api/v1/items/#{second.id}/images/poster")
    assert conn.status == 200
    assert ["image/jpeg" <> _] = get_resp_header(conn, "content-type")
  end
end
