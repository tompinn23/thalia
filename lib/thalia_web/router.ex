defmodule ThaliaWeb.Router do
  use ThaliaWeb, :router

  import ThaliaWeb.UserAuth

  import ThaliaWeb.API.Auth,
    only: [
      require_api_user: 2,
      require_same_origin_cookie: 2,
      fetch_bearer_scope: 2,
      require_bearer: 2
    ]

  pipeline :browser do
    plug :accepts, ["html"]
    plug :fetch_session
    plug :fetch_live_flash
    plug :put_root_layout, html: {ThaliaWeb.Layouts, :root}
    plug :protect_from_forgery
    plug :put_secure_browser_headers
    plug :fetch_current_scope_for_user
  end

  # calliope's JSON API (priv/openapi.yaml), for its existing apps. It has its
  # own pipeline: no HTML layouts, no CSRF form tokens, and its own 401s
  # instead of redirects to the sign-in page. Apps send an access token
  # (Authorization: Bearer); the session plugs let the browser's sign-in
  # work here too. See ThaliaWeb.API.Auth.
  pipeline :api do
    plug :accepts, ["json"]
    plug :fetch_session
    plug :fetch_current_scope_for_user
    plug :fetch_bearer_scope
    plug :require_api_user
    plug :require_same_origin_cookie
  end

  # The endpoints apps call directly (/oauth/token, /device_authorization,
  # /revoke). No session or CSRF check: they're POSTs from apps, not
  # browsers, and prove themselves with the request body (a PKCE verifier,
  # refresh token or device code). Form bodies are parsed by Plug.Parsers in
  # the endpoint. Answers must never be cached (RFC 6749 §5.1).
  pipeline :oauth do
    plug :accepts, ["json"]
    plug :no_store
  end

  # Discovery and the public keys: anyone may read them, and clients should
  # cache them. No :accepts, because clients ask for JWKs as
  # application/jwk-set+json, which Phoenix doesn't know; the format is set
  # so render/3 picks the JSON views.
  pipeline :oauth_public do
    plug :put_format, "json"
    plug :cache_for_five_minutes
  end

  # Public JSON that mustn't be cached: /api/health.
  pipeline :public_json do
    plug :accepts, ["json"]
    plug :no_store
  end

  # /oauth/userinfo: an access token, never the cookie.
  pipeline :bearer do
    plug :accepts, ["json"]
    plug :fetch_bearer_scope
    plug :require_bearer
  end

  # A function plug takes (conn, opts); put_resp_header/3 doesn't fit that
  # shape itself, hence these.
  defp no_store(conn, _opts), do: put_resp_header(conn, "cache-control", "no-store")

  defp cache_for_five_minutes(conn, _opts),
    do: put_resp_header(conn, "cache-control", "public, max-age=300")

  # Liveness, for load balancers and monitors: no credentials.
  scope "/api", ThaliaWeb.API do
    pipe_through :public_json

    get "/health", HealthController, :show
    get "/v1/system/info", SystemController, :info
    get "/v1/setup", SetupController, :show
    post "/v1/setup", SetupController, :create
  end

  scope "/api/v1", ThaliaWeb.API do
    pipe_through :api

    get "/libraries", LibraryController, :index
    get "/libraries/:libraryId", LibraryController, :show
    get "/libraries/:libraryId/filters", LibraryController, :filters
    get "/libraries/:libraryId/recent", LibraryController, :recent
    get "/libraries/:libraryId/items", ItemController, :index
    post "/libraries", LibraryManageController, :create
    put "/libraries/:libraryId/naming", LibraryManageController, :naming
    put "/libraries/:libraryId/settings", LibraryManageController, :settings
    post "/libraries/:libraryId/roots", LibraryManageController, :add_root
    delete "/libraries/:libraryId/roots/:rootId", LibraryManageController, :remove_root
    post "/libraries/:libraryId/trickplay", LibraryManageController, :trickplay
    get "/libraries/:libraryId/scans", ScanController, :index
    post "/libraries/:libraryId/scans", ScanController, :create
    # Before /scans/:scanId, which would take "events" for an id.
    get "/scans/events", ScanController, :events
    get "/scans/:scanId", ScanController, :show
    get "/tasks", TaskController, :index
    get "/settings", SettingController, :index
    get "/system/addresses", SystemController, :addresses
    put "/settings/:key", SettingController, :update
    delete "/trickplay/queue", TaskController, :clear_trickplay
    get "/search/:query", ItemController, :search
    get "/items/:itemId", ItemController, :show
    get "/items/:itemId/children", ItemController, :children
    get "/items/:itemId/episodes", ItemController, :episodes
    get "/items/:itemId/files", ItemController, :files
    get "/items/:itemId/book", ItemController, :book
    get "/items/:itemId/images/:kind", ImageController, :show
    get "/items/:itemId/people/:index/image", ImageController, :person
    get "/downloads/profiles", DownloadController, :profiles
    get "/downloads", DownloadController, :index
    post "/downloads", DownloadController, :create
    get "/downloads/:downloadId", DownloadController, :show
    delete "/downloads/:downloadId", DownloadController, :delete
    get "/downloads/:downloadId/file", DownloadController, :file
    put "/items/:itemId/progress", WatchController, :progress
    put "/items/:itemId/played", WatchController, :played
    delete "/items/:itemId/played", WatchController, :unplayed

    get "/me", MeController, :show
    get "/me/preferences", MeController, :preferences
    put "/me/preferences", MeController, :save_preferences
    get "/me/continue", MeController, :continue
    get "/me/history", MeController, :history
    get "/me/devices", MeController, :devices
    delete "/me/devices/:deviceId", MeController, :revoke_device
    post "/me/password", MeController, :password
    post "/me/sign-out", MeController, :sign_out

    get "/users", UserController, :index
    post "/users", UserController, :create
    patch "/users/:userId", UserController, :update
    delete "/users/:userId", UserController, :delete
    post "/users/:userId/sign-out", UserController, :sign_out
    get "/users/:userId/devices", UserController, :devices
    delete "/users/:userId/devices/:deviceId", UserController, :revoke_device

    get "/clients", ClientController, :index
    get "/audit", SecurityController, :audit
    get "/keys", SecurityController, :keys
    post "/keys/rotate", SecurityController, :rotate
    post "/clients", ClientController, :create
    delete "/clients/:clientId", ClientController, :delete

    get "/now-playing", NowPlayingController, :index

    for {path, kind} <- [{"/collections", :collection}, {"/playlists", :playlist}] do
      get path, ListController, :index, assigns: %{kind: kind}
      post path, ListController, :create, assigns: %{kind: kind}
      get "#{path}/:listId", ListController, :show, assigns: %{kind: kind}
      patch "#{path}/:listId", ListController, :update, assigns: %{kind: kind}
      delete "#{path}/:listId", ListController, :delete, assigns: %{kind: kind}
      get "#{path}/:listId/items", ListController, :items, assigns: %{kind: kind}
      post "#{path}/:listId/items", ListController, :add_items, assigns: %{kind: kind}

      delete "#{path}/:listId/items/:itemId", ListController, :remove_item, assigns: %{kind: kind}
    end

    put "/playlists/:listId/items", ListController, :set_items, assigns: %{kind: :playlist}

    get "/files/:fileId/trickplay", TrickplayController, :show
    get "/files/:fileId/trickplay/:name", TrickplayController, :sheet
    get "/files/:fileId/segments", SegmentController, :index
    get "/files/:fileId/chapters", ChapterController, :index
    get "/files/:fileId/chapters/:name", ChapterController, :image
    # HEAD too: Plug.Head turns it into a GET, and the adapter leaves out the body.
    get "/files/:fileId/stream", StreamController, :show
    get "/files/:fileId/subtitles/:name", SubtitleController, :show
    get "/files/:fileId/fonts/:streamIndex", SubtitleController, :font
    post "/items/:itemId/playback", PlaybackController, :start
    get "/sessions/:sessionId/:name", SessionController, :show
    delete "/sessions/:sessionId", SessionController, :delete
  end

  scope "/", ThaliaWeb.OAuth do
    pipe_through :oauth_public

    get "/.well-known/openid-configuration", MetadataController, :index
    get "/.well-known/oauth-authorization-server", MetadataController, :index
    get "/oauth/jwks", MetadataController, :jwks
  end

  scope "/oauth", ThaliaWeb.OAuth do
    pipe_through :oauth

    post "/token", TokenController, :token
    post "/device_authorization", TokenController, :device_authorization
    post "/revoke", TokenController, :revoke
  end

  # Browser pages: the session says who's signed in, but signing in isn't
  # required here, because /authorize handles that itself (see
  # ThaliaWeb.OAuth.AuthorizeController).
  scope "/oauth", ThaliaWeb.OAuth do
    pipe_through :browser

    get "/authorize", AuthorizeController, :authorize
    # The consent page's answer. In :browser, so it gets the CSRF check.
    post "/authorize", AuthorizeController, :consent
    get "/device", AuthorizeController, :device
  end

  scope "/oauth", ThaliaWeb.OAuth do
    pipe_through :bearer

    get "/userinfo", UserinfoController, :show
    post "/userinfo", UserinfoController, :show
  end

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
      live "/books/:id", BookLive, :show
      live "/listen/:id", ListenLive, :show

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

    get "/media/items/:id/images/:kind", ImageController, :show
    get "/media/items/:id/people/:index/image", ImageController, :person
  end

  # Admin pages: the same plug, plus :require_admin, which sends anyone who
  # isn't an admin back home, and sudo mode (a sign-in in the last 10 minutes).
  # A separate live_session, because navigating into it re-runs the on_mount checks.
  scope "/admin", ThaliaWeb.AdminLive do
    pipe_through [:browser, :require_authenticated_user, :require_sudo_mode]

    live_session :require_admin,
      on_mount: [
        {ThaliaWeb.UserAuth, :require_authenticated},
        {ThaliaWeb.UserAuth, :require_admin},
        {ThaliaWeb.UserAuth, :require_sudo_mode},
        ThaliaWeb.Nav
      ] do
      live "/", Libraries, :index
      live "/metadata", Metadata, :index
      live "/tasks", Tasks, :index
      live "/health", Health, :index
      live "/server", Server, :index
      live "/playback", Playback, :index
      live "/users", Users, :index
      live "/apps", Apps, :index
      live "/security", Security, :index
      live "/logs", Logs, :index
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
