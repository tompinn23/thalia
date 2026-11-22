defmodule ThaliaWeb.HomeLive do
  @moduledoc "The home page: the banner, continue watching, and each library's newest additions."
  use ThaliaWeb, :live_view

  alias Thalia.Accounts.Scope
  alias Thalia.Media

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <%= if @dashboard.rows == [] do %>
        <.notice id="no-libraries" title="No libraries yet">
          <p>An admin can add one, then scan it. New shows and movies show up here.</p>
          <.button :if={Scope.admin?(@current_scope)} variant="primary" navigate={~p"/admin"}>
            Add a library
          </.button>
        </.notice>
      <% else %>
        <.hero_carousel :if={@dashboard.hero != []} slides={@dashboard.hero} />
        <.continue_row
          :if={@dashboard.continue_watching != []}
          entries={@dashboard.continue_watching}
        />
        <.media_row
          :for={row <- @dashboard.rows}
          id={"library-row-#{row.library.id}"}
          title={"Recently added in #{row.library.name}"}
          items={row.recent}
          see_all={~p"/libraries/#{row.library.id}"}
          empty="Nothing scanned yet."
        />
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    # The dashboard is a few short, nested lists, so plain assigns are fine
    # here; long lists (a whole library, search results) use streams.
    {:ok,
     socket
     |> assign(:page_title, "Home")
     |> assign(:dashboard, Media.dashboard(socket.assigns.current_scope))}
  end
end
