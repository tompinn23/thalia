defmodule ThaliaWeb.SetupLiveTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest

  @token "test-setup-token"

  # The setup token lives in one process for the whole server: give it a known one, and put
  # back what it had after.
  setup do
    original = :sys.get_state(Thalia.Setup)
    :sys.replace_state(Thalia.Setup, &%{&1 | token: @token, claimed: false, failures: []})
    on_exit(fn -> :sys.replace_state(Thalia.Setup, fn _ -> original end) end)
  end

  test "the first admin is made with the setup token", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/setup")
    assert has_element?(view, "#setup-form")

    view
    |> form("#setup-form", setup: %{token: "guess", username: "zoe", password: "a long password"})
    |> render_submit()

    assert has_element?(view, "#setup-form")

    assert {:error, {:live_redirect, %{to: "/users/log-in"}}} =
             view
             |> form("#setup-form",
               setup: %{token: @token, username: "zoe", password: "a long password"}
             )
             |> render_submit()

    {:ok, view, _html} = live(conn, ~p"/setup")
    refute has_element?(view, "#setup-form")
  end
end
