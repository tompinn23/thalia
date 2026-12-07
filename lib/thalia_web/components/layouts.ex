defmodule ThaliaWeb.Layouts do
  @moduledoc """
  The app shell: the sidebar, the top bar with search, and the flash messages.
  """
  use ThaliaWeb, :html

  # Embed all files in layouts/* within this module.
  embed_templates "layouts/*"

  @account_links [
    %{path: "/account", label: "Profile", icon: "hero-user"},
    %{path: "/account/playback", label: "Playback", icon: "hero-play-circle"},
    %{path: "/users/settings", label: "Email & password", icon: "hero-lock-closed"},
    %{path: "/account/devices", label: "Devices", icon: "hero-device-phone-mobile"},
    %{path: "/account/downloads", label: "Downloads", icon: "hero-arrow-down-tray"}
  ]

  @admin_links [
    %{path: "/admin", label: "Libraries", icon: "hero-building-library"},
    %{path: "/admin/metadata", label: "Metadata", icon: "hero-identification"},
    %{path: "/admin/tasks", label: "Tasks", icon: "hero-cpu-chip"},
    %{path: "/admin/health", label: "Health", icon: "hero-heart"},
    %{path: "/admin/server", label: "Server", icon: "hero-server"},
    %{path: "/admin/playback", label: "Playback", icon: "hero-play-circle"},
    %{path: "/admin/users", label: "Users", icon: "hero-users"},
    %{path: "/admin/apps", label: "Apps", icon: "hero-squares-2x2"},
    %{path: "/admin/security", label: "Security", icon: "hero-shield-check"},
    %{path: "/admin/logs", label: "Logs", icon: "hero-document-text"}
  ]

  @doc """
  Renders the app layout. Pages inside the app pass `nav={@nav}` (assigned by
  `ThaliaWeb.Nav`); sign-in and setup pages pass `bare` instead and get a
  centred card with no sidebar.

  ## Examples

      <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
        <h1>Content</h1>
      </Layouts.app>
  """
  attr :flash, :map, required: true, doc: "the map of flash messages"

  attr :current_scope, :map,
    default: nil,
    doc: "the current [scope](https://phoenix.hexdocs.pm/scopes.html)"

  attr :nav, :map, default: nil, doc: "sidebar state from ThaliaWeb.Nav"
  attr :bare, :boolean, default: false, doc: "no sidebar: a centred card"

  slot :inner_block, required: true

  def app(%{bare: true} = assigns) do
    ~H"""
    <main class="grid min-h-screen place-items-center px-4 py-12">
      <div class="w-full max-w-md">
        <.link navigate={~p"/"} class="mb-8 flex items-center justify-center gap-3">
          <img src={~p"/images/calliope-mark.svg"} alt="" width="36" height="36" />
          <span class="font-display text-2xl tracking-wide">calliope</span>
        </.link>
        <div class="border border-line bg-surface p-8">
          {render_slot(@inner_block)}
        </div>
      </div>
    </main>
    <.flash_group flash={@flash} />
    """
  end

  def app(assigns) do
    assigns =
      assigns
      |> assign_new(:nav, fn -> %{path: "/", libraries: [], admin?: false} end)
      |> assign(:settings?, settings_path?(assigns.nav[:path] || "/"))
      |> assign(:account_links, @account_links)
      |> assign(:admin_links, @admin_links)

    ~H"""
    <div class="flex min-h-screen">
      <aside
        id="sidebar"
        class={[
          "sticky top-0 flex h-screen shrink-0 flex-col border-r border-line bg-surface",
          "w-16 transition-[width] duration-200 md:w-60 collapsed:md:w-16"
        ]}
        aria-label="Main"
      >
        <button
          type="button"
          id="sidebar-toggle"
          class="flex h-16 w-full cursor-pointer items-center gap-3 px-4 text-left"
          title="Collapse or expand"
          phx-click={JS.toggle_attribute({"data-sidebar", "collapsed", "expanded"}, to: "html")}
        >
          <img src={~p"/images/calliope-mark.svg"} alt="" width="30" height="30" class="shrink-0" />
          <span class="hidden font-display text-xl tracking-wide md:inline collapsed:md:hidden">
            calliope
          </span>
        </button>

        <nav class="flex-1 overflow-y-auto px-2 py-2" aria-label="Sections">
          <%= if @settings? do %>
            <.nav_link path="/" icon="hero-arrow-left" label="Back to calliope" current={nil} />
            <.nav_heading>Account</.nav_heading>
            <.nav_link :for={l <- @account_links} {l} current={@nav.path} />
            <%= if @nav.admin? do %>
              <.nav_heading>Admin</.nav_heading>
              <.nav_link :for={l <- @admin_links} {l} current={@nav.path} />
            <% end %>
          <% else %>
            <.nav_link path="/" icon="hero-home" label="Home" current={@nav.path} />
            <.nav_link
              path="/collections"
              icon="hero-rectangle-stack"
              label="Collections"
              current={@nav.path}
            />
            <.nav_link
              path="/playlists"
              icon="hero-queue-list"
              label="Playlists"
              current={@nav.path}
            />
            <%= if @nav.libraries != [] do %>
              <.nav_heading>Libraries</.nav_heading>
              <.nav_link
                :for={library <- @nav.libraries}
                path={"/libraries/#{library.id}"}
                icon={library_icon(library.type)}
                label={library.name}
                current={@nav.path}
              />
            <% end %>
          <% end %>
        </nav>

        <div :if={@current_scope} class="border-t border-line px-2 py-2">
          <.link
            navigate={~p"/account"}
            class="flex items-center gap-3 px-2 py-2 text-sm text-muted transition hover:text-ink"
            title={"#{@current_scope.user.username}: account"}
          >
            <.avatar name={@current_scope.user.username} />
            <span class="hidden truncate md:inline collapsed:md:hidden">
              {@current_scope.user.username}
            </span>
          </.link>
          <.link
            href={~p"/users/log-out"}
            method="delete"
            id="sign-out"
            class="flex items-center gap-3 px-2 py-2 text-sm text-muted transition hover:text-ink"
            title="Sign out"
          >
            <.icon name="hero-arrow-right-start-on-rectangle" class="size-5 shrink-0 mx-1.5" />
            <span class="hidden md:inline collapsed:md:hidden">Sign out</span>
          </.link>
        </div>
      </aside>

      <div class="flex min-w-0 flex-1 flex-col">
        <header class="flex h-16 items-center justify-end gap-4 px-[clamp(16px,4vw,48px)]">
          <form id="nav-search" phx-submit="nav_search" class="relative w-full max-w-xs" role="search">
            <.icon
              name="hero-magnifying-glass"
              class="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted"
            />
            <input
              type="search"
              name="q"
              placeholder="Search"
              aria-label="Search titles"
              autocomplete="off"
              class="w-full border border-transparent bg-surface-2/70 py-2 pr-3 pl-9 text-sm outline-none transition placeholder:text-muted focus:border-accent focus:bg-surface-2"
            />
          </form>
        </header>
        <main class="flex-1 pb-16">
          {render_slot(@inner_block)}
        </main>
      </div>
    </div>

    <.flash_group flash={@flash} />
    """
  end

  defp settings_path?(path), do: path =~ ~r{^/(account|admin|users/settings)(/|$)}

  attr :path, :string, required: true
  attr :label, :string, required: true
  attr :icon, :string, required: true
  attr :current, :any, default: nil

  defp nav_link(assigns) do
    assigns = assign(assigns, :active?, active?(assigns.path, assigns.current))

    ~H"""
    <.link
      navigate={@path}
      title={@label}
      aria-current={@active? && "page"}
      class={[
        "group flex items-center gap-3 border-l-2 px-3 py-2 text-sm transition",
        if(@active?,
          do: "border-accent bg-surface-2 text-ink",
          else: "border-transparent text-muted hover:bg-surface-2/60 hover:text-ink"
        )
      ]}
    >
      <.icon name={@icon} class="size-5 shrink-0" />
      <span class="hidden truncate md:inline collapsed:md:hidden">{@label}</span>
    </.link>
    """
  end

  # "/" and the section roots only match themselves; other links match their subpages too.
  defp active?(_path, nil), do: false
  defp active?(path, current) when path in ["/", "/account", "/admin"], do: path == current
  defp active?(path, current), do: current == path or String.starts_with?(current, path <> "/")

  slot :inner_block, required: true

  defp nav_heading(assigns) do
    ~H"""
    <p class="mt-5 mb-1 hidden px-3 text-xs font-semibold uppercase tracking-wider text-muted/70 md:block collapsed:md:hidden">
      {render_slot(@inner_block)}
    </p>
    """
  end

  @doc """
  Shows the flash group with standard titles and content.

  ## Examples

      <.flash_group flash={@flash} />
  """
  attr :flash, :map, required: true, doc: "the map of flash messages"
  attr :id, :string, default: "flash-group", doc: "the optional id of flash container"

  def flash_group(assigns) do
    ~H"""
    <div id={@id} aria-live="polite">
      <.flash kind={:info} flash={@flash} />
      <.flash kind={:error} flash={@flash} />

      <.flash
        id="client-error"
        kind={:error}
        title={gettext("We can't find the internet")}
        phx-disconnected={
          show(".phx-client-error #client-error")
          |> JS.remove_attribute("hidden", to: ".phx-client-error #client-error")
        }
        phx-connected={hide("#client-error") |> JS.set_attribute({"hidden", ""})}
        hidden
      >
        {gettext("Attempting to reconnect")}
        <.icon name="hero-arrow-path" class="ml-1 size-3 motion-safe:animate-spin" />
      </.flash>

      <.flash
        id="server-error"
        kind={:error}
        title={gettext("Something went wrong!")}
        phx-disconnected={
          show(".phx-server-error #server-error")
          |> JS.remove_attribute("hidden", to: ".phx-server-error #server-error")
        }
        phx-connected={hide("#server-error") |> JS.set_attribute({"hidden", ""})}
        hidden
      >
        {gettext("Attempting to reconnect")}
        <.icon name="hero-arrow-path" class="ml-1 size-3 motion-safe:animate-spin" />
      </.flash>
    </div>
    """
  end

  defp library_icon(:shows), do: "hero-tv"
  defp library_icon(:audiobooks), do: "hero-book-open"
  defp library_icon(_movies), do: "hero-film"
end
