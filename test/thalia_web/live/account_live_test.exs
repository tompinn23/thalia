defmodule ThaliaWeb.AccountLiveTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest

  setup :register_and_log_in_user

  test "profile shows who is signed in", %{conn: conn, user: user} do
    {:ok, view, html} = live(conn, ~p"/account")
    assert has_element?(view, "#profile")
    assert html =~ user.username

    # in the account section the sidebar shows the account links
    assert has_element?(view, ~s(#sidebar a[href="/account/playback"]))
    refute has_element?(view, ~s(#sidebar a[href="/admin"]))
  end

  test "saving playback preferences reports the stub", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/account/playback")
    html = view |> form("#playback-form") |> render_submit()
    assert html =~ "isn&#39;t implemented yet"
  end

  test "devices and downloads are empty", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/account/devices")
    assert has_element?(view, "#no-devices")

    {:ok, view, _html} = live(conn, ~p"/account/downloads")
    assert has_element?(view, "#no-downloads")
  end

  test "this device page waits for the probe, then shows it", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/device")
    refute has_element?(view, "#device-report")

    render_hook(view, "probed", %{"report" => [["Video", [["H.264", true]]]]})
    assert has_element?(view, "#device-report")
  end

  test "connecting a device with an unknown code", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/connect?user_code=ABCD-EFGH")
    html = view |> form("#connect-form") |> render_submit()
    assert html =~ "isn&#39;t waiting to sign in"
  end
end
