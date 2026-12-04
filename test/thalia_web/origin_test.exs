defmodule ThaliaWeb.OriginTest do
  use ExUnit.Case, async: true

  test "a page on one of the server's hosts may connect, whatever scheme and port the proxy adds" do
    host = URI.parse(Thalia.OAuth.issuer()).host
    assert ThaliaWeb.Origin.allowed?(URI.parse("https://#{host}"))
    assert ThaliaWeb.Origin.allowed?(URI.parse("http://#{host}:4000"))
    refute ThaliaWeb.Origin.allowed?(URI.parse("https://evil.example.com"))
  end
end
