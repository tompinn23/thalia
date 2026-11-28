defmodule ThaliaWeb.ErrorJSONTest do
  use ThaliaWeb.ConnCase, async: true

  test "renders 404 in calliope's Error shape" do
    assert ThaliaWeb.ErrorJSON.render("404.json", %{}) ==
             %{status: 404, title: "Not Found", details: %{}}
  end

  test "renders 500 in calliope's Error shape" do
    assert ThaliaWeb.ErrorJSON.render("500.json", %{}) ==
             %{status: 500, title: "Internal Server Error", details: %{}}
  end
end
