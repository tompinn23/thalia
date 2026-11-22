defmodule ThaliaWeb.Nav do
  @moduledoc """
  An `on_mount` hook for every page inside the app shell. It assigns `@nav`,
  which `<Layouts.app nav={@nav}>` uses to draw the sidebar:

    * `:path` - the current path, to highlight the active link
    * `:libraries` - the libraries listed in the sidebar
    * `:admin?` - whether to show the admin links

  It also handles the search box in the top bar for every page, using
  `attach_hook/4`, so no LiveView has to implement a "nav_search" event.
  """

  import Phoenix.Component, only: [assign: 3]
  import Phoenix.LiveView

  alias Thalia.Accounts.Scope
  alias Thalia.Media

  def on_mount(:default, _params, _session, socket) do
    scope = socket.assigns[:current_scope]

    nav = %{
      path: "/",
      libraries: if(scope, do: Media.list_libraries(scope), else: []),
      admin?: Scope.admin?(scope)
    }

    socket =
      socket
      |> assign(:nav, nav)
      |> attach_hook(:nav_path, :handle_params, &put_path/3)
      |> attach_hook(:nav_search, :handle_event, &search/3)

    {:cont, socket}
  end

  defp put_path(_params, url, socket) do
    path = URI.parse(url).path
    {:cont, assign(socket, :nav, %{socket.assigns.nav | path: path})}
  end

  defp search("nav_search", %{"q" => q}, socket) do
    q = String.trim(q)
    path = if q == "", do: "/search", else: "/search?" <> URI.encode_query(q: q)
    {:halt, push_navigate(socket, to: path)}
  end

  defp search(_event, _params, socket), do: {:cont, socket}
end
