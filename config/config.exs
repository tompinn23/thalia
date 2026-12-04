# This file is responsible for configuring your application
# and its dependencies with the aid of the Config module.
#
# This configuration file is loaded before any dependency and
# is restricted to this project.

# General application configuration
import Config

config :thalia, :scopes,
  user: [
    default: true,
    module: Thalia.Accounts.Scope,
    assign_key: :current_scope,
    access_path: [:user, :id],
    schema_key: :user_id,
    schema_type: :id,
    schema_table: :users,
    test_data_fixture: Thalia.AccountsFixtures,
    test_setup_helper: :register_and_log_in_user
  ]

config :thalia,
  ecto_repos: [Thalia.Repo],
  generators: [timestamp_type: :utc_datetime]

# Where the server keeps what it makes or downloads, e.g. provider artwork.
config :thalia, :data_dir, Path.expand("../data", __DIR__)

# The ffmpeg command-line tool, for trickplay, intro and credits detection and transcoding: the
# static build native/ffmpeg/cli/fetch-cli.sh downloads. See Thalia.FFmpeg.
config :thalia,
       :ffmpeg,
       Path.expand(
         case :os.type() do
           {:win32, _} -> "../native/ffmpeg/build/cli/windows-x86_64/ffmpeg.exe"
           {:unix, :darwin} -> "../native/ffmpeg/build/cli/macos-aarch64/ffmpeg"
           {:unix, _} -> "../native/ffmpeg/build/cli/linux-x86_64/ffmpeg"
         end,
         __DIR__
       )

# Seek-bar thumbnails. See Thalia.Trickplay and Thalia.Trickplay.Queue for every setting.
config :thalia, :trickplay, enabled: true, width: 320, interval_seconds: 10, columns: 10, rows: 10

# Chapter pictures (Thalia.ChapterImages), made as files are first asked for their chapters
config :thalia, :chapter_images, enabled: true, width: 320

# Announces the server on the local network (Thalia.Discovery). InetMonitor: mdns_lite's
# default monitor is for Nerves.
config :thalia, :discovery, enabled: true
config :mdns_lite, if_monitor: MdnsLite.InetMonitor, hosts: [:hostname], services: []

# Intro and credits detection and automatic trickplay run nightly between these times (server
# local time). See Thalia.NightlyWindow.
config :thalia, :nightly_window, {~T[02:00:00], ~T[06:00:00]}

# Intro and credits detection. See Thalia.Segments.Queue.
config :thalia, :segments, enabled: true, threads: 4

# Configure the endpoint
config :thalia, ThaliaWeb.Endpoint,
  url: [host: "localhost"],
  adapter: Bandit.PhoenixAdapter,
  render_errors: [
    formats: [html: ThaliaWeb.ErrorHTML, json: ThaliaWeb.ErrorJSON],
    layout: false
  ],
  pubsub_server: Thalia.PubSub,
  live_view: [signing_salt: "SIv6mwyH"]

# Configure LiveView
config :phoenix_live_view,
  # the attribute set on all root tags. Used for Phoenix.LiveView.ColocatedCSS.
  root_tag_attribute: "phx-r"

# Configure the mailer
#
# By default it uses the "Local" adapter which stores the emails
# locally. You can see the emails in your browser, at "/dev/mailbox".
#
# For production it's recommended to configure a different adapter
# at the `config/runtime.exs`.
config :thalia, Thalia.Mailer, adapter: Swoosh.Adapters.Local

# Configure esbuild (the version is required)
config :esbuild,
  version: "0.25.4",
  thalia: [
    # JASSUB's WebAssembly and default font are files the worker fetches by URL. Its own
    # import.meta.url fallbacks go unused (the URLs are passed in), so their warning is noise.
    args:
      ~w(js/app.js --bundle --target=es2022 --outdir=../priv/static/assets/js --external:/fonts/* --external:/images/* --alias:@=.) ++
        ~w(--loader:.wasm=file --loader:.woff2=file --public-path=/assets/js --log-override:empty-import-meta=silent),
    cd: Path.expand("../assets", __DIR__),
    # assets/vendor/packages: npm packages vendored as published (JASSUB and what it imports).
    env: %{
      "NODE_PATH" => [
        Path.expand("../deps", __DIR__),
        Mix.Project.build_path(),
        Path.expand("../assets/vendor/packages", __DIR__)
      ]
    }
  ],
  # JASSUB's worker (libass in WebAssembly), served beside app.js: a module worker, so ESM.
  jassub_worker: [
    args:
      ~w(vendor/packages/jassub/dist/worker/worker.js --bundle --format=esm --target=es2022 --outfile=../priv/static/assets/js/jassub-worker.js),
    cd: Path.expand("../assets", __DIR__),
    env: %{"NODE_PATH" => Path.expand("../assets/vendor/packages", __DIR__)}
  ]

# Configure tailwind (the version is required)
config :tailwind,
  version: "4.3.3",
  thalia: [
    args: ~w(
      --input=assets/css/app.css
      --output=priv/static/assets/css/app.css
    ),
    cd: Path.expand("..", __DIR__),
    env: %{"NODE_PATH" => [Path.expand("../deps", __DIR__), Mix.Project.build_path()]}
  ]

# Configure Elixir's Logger
config :logger, :default_formatter,
  format: "$time $metadata[$level] $message\n",
  metadata: [:request_id]

# Use Jason for JSON parsing in Phoenix
config :phoenix, :json_library, Jason

# Import environment specific config. This must remain at the bottom
# of this file so it overrides the configuration defined above.
import_config "#{config_env()}.exs"
