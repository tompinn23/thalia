defmodule ThaliaWeb.Router do
  use ThaliaWeb, :router

  import ThaliaWeb.UserAuth

  pipeline :browser do
    plug :accepts, ["html"]
    plug :fetch_session
    plug :fetch_live_flash
    plug :put_root_layout, html: {ThaliaWeb.Layouts, :root}
    plug :protect_from_forgery
    plug :put_secure_browser_headers
    plug :fetch_current_scope_for_user
  end

  pipeline :api do
    plug :accepts, ["json"]
  end

  # Other scopes may use custom stacks.
  # scope "/api", ThaliaWeb do
  #   pipe_through :api
  # end

  # Enable LiveDashboard and Swoosh mailbox preview in development
  if Application.compile_env(:thalia, :dev_routes) do
    # If you want to use the LiveDashboard in production, you should put
    # it behind authentication and allow only admins to access it.
    # If your application does not have an admins-only section yet,
    # you can use Plug.BasicAuth to set up some basic authentication
    # as long as you are also using SSL (which you should anyway).
    import Phoenix.LiveDashboard.Router

    scope "/dev" do
      pipe_through :browser

      live_dashboard "/dashboard", metrics: ThaliaWeb.Telemetry
      forward "/mailbox", Plug.Swoosh.MailboxPreview
    end
  end

  ## calliope

  # Everything in the app needs a signed-in user, so these routes sit behind
  # the :require_authenticated_user plug (for the first, dead render) and the
  # :require_authenticated on_mount (for the live connection).
  # ThaliaWeb.Nav then loads the sidebar for every page in the shell.
  scope "/", ThaliaWeb do
    pipe_through [:browser, :require_authenticated_user]

    live_session :require_authenticated_user,
      on_mount: [{ThaliaWeb.UserAuth, :require_authenticated}, ThaliaWeb.Nav] do
      live "/", HomeLive, :index
      live "/search", SearchLive, :index
      live "/libraries/:id", LibraryLive, :show
      live "/movies/:id", MovieLive, :show
      live "/shows/:id", ShowLive, :show
      live "/play/:id", PlayLive, :show
      live "/watch/:id", WatchLive, :show

      live "/collections", ListLive.Index, :collection
      live "/collections/:id", ListLive.Show, :collection
      live "/playlists", ListLive.Index, :playlist
      live "/playlists/:id", ListLive.Show, :playlist

      live "/account", AccountLive.Profile, :show
      live "/account/playback", AccountLive.Playback, :edit
      live "/account/devices", AccountLive.Devices, :index
      live "/account/downloads", AccountLive.Downloads, :index

      live "/device", DeviceLive, :show
      live "/connect", ConnectLive, :new

      # phx.gen.auth: email and password (needs a recent sign-in, "sudo mode")
      live "/users/settings", UserLive.Settings, :edit
    end

    post "/users/update-password", UserSessionController, :update_password
  end

  # Admin pages: the same plug, plus :require_admin, which sends anyone who
  # isn't an admin back home. A separate live_session, because navigating
  # into it re-runs the on_mount checks.
  scope "/admin", ThaliaWeb.AdminLive do
    pipe_through [:browser, :require_authenticated_user]

    live_session :require_admin,
      on_mount: [
        {ThaliaWeb.UserAuth, :require_authenticated},
        {ThaliaWeb.UserAuth, :require_admin},
        ThaliaWeb.Nav
      ] do
      live "/", Libraries, :index
      live "/tasks", Tasks, :index
      live "/health", Health, :index
      live "/server", Server, :index
      live "/playback", Playback, :index
      live "/users", Users, :index
      live "/apps", Apps, :index
      live "/security", Security, :index
    end
  end

  # Signing in and first-run setup work without an account.
  scope "/", ThaliaWeb do
    pipe_through [:browser]

    live_session :current_user,
      on_mount: [{ThaliaWeb.UserAuth, :mount_current_scope}] do
      live "/users/register", UserLive.Registration, :new
      live "/users/log-in", UserLive.Login, :new
      live "/setup", SetupLive, :new
    end

    post "/users/log-in", UserSessionController, :create
    delete "/users/log-out", UserSessionController, :delete
  end
end
