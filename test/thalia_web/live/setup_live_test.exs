defmodule ThaliaWeb.SetupLiveTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest

  test "with the stub, setup says the server is set up already", %{conn: conn} do
    {:ok, view, html} = live(conn, ~p"/setup")
    assert html =~ "All set"
    refute has_element?(view, "#setup-form")
  end
end
