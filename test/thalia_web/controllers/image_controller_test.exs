defmodule ThaliaWeb.ImageControllerTest do
  use ThaliaWeb.ConnCase

  alias Thalia.Media.{Item, Library}
  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Repo

  @url "https://artworks.example/posters/78874-1.jpg"

  setup %{conn: conn} do
    library = Repo.insert!(%Library{name: "TV", type: :shows})

    item =
      Repo.insert!(%Item{
        library_id: library.id,
        key: "show:firefly",
        type: :show,
        title: "Firefly",
        sort_title: "firefly"
      })

    Repo.insert!(%ItemMetadata{
      item_id: item.id,
      images: %{"poster" => @url},
      fetched_at: DateTime.utc_now(:second)
    })

    # As if it was downloaded before: the file is named after the URL's hash
    hash = :crypto.hash(:sha256, @url) |> Base.encode16(case: :lower)

    path =
      Path.join([Application.fetch_env!(:thalia, :data_dir), "metadata-images", hash <> ".jpg"])

    File.mkdir_p!(Path.dirname(path))
    File.cp!(Path.expand("../../support/fixtures/images/680x1000.jpg", __DIR__), path)
    on_exit(fn -> File.rm(path) end)

    %{conn: conn, item: item, original: File.read!(path)}
  end

  describe "signed in" do
    setup :register_and_log_in_user

    test "sends the kept image as it is, or scaled to a width", %{conn: conn} = context do
      original = conn |> get(~p"/media/items/#{context.item.id}/images/poster")
      assert response(original, 200) == context.original

      scaled = conn |> get(~p"/media/items/#{context.item.id}/images/poster?width=160")
      assert response_content_type(scaled, :jpg)
      assert byte_size(response(scaled, 200)) < byte_size(context.original)
      assert get_resp_header(scaled, "etag") != get_resp_header(original, "etag")

      assert conn
             |> get(~p"/media/items/#{context.item.id}/images/poster?width=0")
             |> response(400)
    end

    test "304s for the ETag the browser has", %{conn: conn, item: item} do
      conn = get(conn, ~p"/media/items/#{item.id}/images/poster?width=160")
      [etag] = get_resp_header(conn, "etag")

      conn = conn |> recycle() |> put_req_header("if-none-match", etag)
      assert conn |> get(~p"/media/items/#{item.id}/images/poster?width=160") |> response(304)
    end

    @tag :tmp_dir
    test "sends a local image file, and 404s once it's gone",
         %{conn: conn, item: item} = context do
      banner = Path.join(context.tmp_dir, "banner.png")
      File.cp!(Path.expand("../../support/fixtures/images/100x50.png", __DIR__), banner)

      Repo.get!(ItemMetadata, item.id)
      |> Ecto.Changeset.change(images: %{"poster" => @url, "banner" => banner})
      |> Repo.update!()

      original = conn |> get(~p"/media/items/#{item.id}/images/banner")
      assert response(original, 200) == File.read!(banner)
      assert response_content_type(original, :png)

      scaled = conn |> get(~p"/media/items/#{item.id}/images/banner?width=40")
      assert response_content_type(scaled, :png)
      assert response(scaled, 200) != File.read!(banner)

      File.rm!(banner)
      assert conn |> get(~p"/media/items/#{item.id}/images/banner") |> response(404)
    end

    test "404s for a kind the item has no image of", %{conn: conn, item: item} do
      assert conn |> get(~p"/media/items/#{item.id}/images/backdrop") |> response(404)
      assert conn |> get(~p"/media/items/#{item.id}/images/nonsense") |> response(404)
    end
  end

  test "needs a signed-in user", %{conn: conn, item: item} do
    assert conn |> get(~p"/media/items/#{item.id}/images/poster") |> redirected_to() =~ "/log-in"
  end
end
