defmodule ThaliaWeb.AdminMetadataLiveTest do
  use ThaliaWeb.ConnCase

  import Ecto.Query
  import Phoenix.LiveViewTest
  import Thalia.AccountsFixtures

  alias Thalia.Metadata.ProviderConfig
  alias Thalia.Repo

  setup %{conn: conn} do
    %{conn: log_in_user(conn, admin_fixture())}
  end

  defp chain, do: Repo.all(from p in ProviderConfig, order_by: p.position, select: p.name)

  test "adds, edits, reorders and removes a Sonarr", %{conn: conn} do
    local = Repo.get_by!(ProviderConfig, kind: :local)
    {:ok, view, _html} = live(conn, ~p"/admin/metadata")

    assert has_element?(view, "#provider-#{local.id}")
    refute has_element?(view, "#remove-#{local.id}")

    view |> element("#add-provider") |> render_click()

    view
    |> form("#add-provider-form",
      provider_config: %{kind: "sonarr", name: "Anime", url: "http://sonarr:8989", api_key: "k1"}
    )
    |> render_submit()

    sonarr = Repo.get_by!(ProviderConfig, name: "Anime")
    assert has_element?(view, "#provider-#{sonarr.id}")
    assert chain() == ["Local .nfo files", "Anime"]

    view |> element("#move-up-#{sonarr.id}") |> render_click()
    assert chain() == ["Anime", "Local .nfo files"]

    # A blank key keeps the saved one
    view |> element("#edit-#{sonarr.id}") |> render_click()

    view
    |> form("#edit-provider-#{sonarr.id}", provider: %{name: "Anime Sonarr", api_key: ""})
    |> render_submit()

    assert %{name: "Anime Sonarr", api_key: "k1"} = Repo.get!(ProviderConfig, sonarr.id)

    view |> element("#remove-#{sonarr.id}") |> render_click()
    refute has_element?(view, "#provider-#{sonarr.id}")
    assert chain() == ["Local .nfo files"]
  end

  test "fanart.tv needs only a key", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/admin/metadata")
    view |> element("#add-provider") |> render_click()

    # Choosing it takes the URL field away
    view |> form("#add-provider-form", provider_config: %{kind: "fanart"}) |> render_change()
    refute has_element?(view, "#add-provider-form input[name='provider_config[url]']")

    view
    |> form("#add-provider-form", provider_config: %{kind: "fanart", name: "Art", api_key: "k"})
    |> render_submit()

    assert %{kind: :fanart, url: nil, api_key: "k"} = Repo.get_by!(ProviderConfig, name: "Art")
  end

  test "a Sonarr needs a URL and a key", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/admin/metadata")
    view |> element("#add-provider") |> render_click()

    view
    |> form("#add-provider-form", provider_config: %{kind: "sonarr", name: "S", url: "sonarr"})
    |> render_submit()

    assert chain() == ["Local .nfo files"]
  end
end
