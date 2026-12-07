import Config

# Only in tests, remove the complexity from the password hashing algorithm
config :pbkdf2_elixir, :rounds, 1

# The OAuth issuer, which config/runtime.exs sets everywhere else.
config :thalia, ThaliaWeb.OAuth, issuer: "http://localhost:4000"

# Configure your database
#
# The MIX_TEST_PARTITION environment variable can be used
# to provide built-in test partitioning in CI environment.
# Run `mix help test` for more information.
config :thalia, :data_dir, Path.expand("../tmp/test-data", __DIR__)

# Timed scans would start on their own in the middle of tests: tests call
# Thalia.Scanner.Timer.start_due_scans/0 themselves.
config :thalia, :timed_scans, false

# Every scan would queue intro and credits detection, which would outlive the test that
# scanned. Tests run Thalia.Segments.Detector themselves.
config :thalia, :segments, enabled: false
config :thalia, :discovery, enabled: false
# Downloads would be made in the background, outliving the test that asked: tests make them
# with Thalia.Downloads.Worker.make/1.
config :thalia, :downloads, enabled: false
config :thalia, :chapter_images, enabled: false
config :mdns_lite, skip_udp: true

config :thalia, Thalia.Repo,
  database: Path.expand("../thalia_test.db", __DIR__),
  pool_size: 5,
  pool: Ecto.Adapters.SQL.Sandbox

# We don't run a server during test. If one is required,
# you can enable the server option below.
config :thalia, ThaliaWeb.Endpoint,
  http: [ip: {127, 0, 0, 1}, port: 4002],
  secret_key_base: "Z8+advFw57kTQYWIY2+YTr6HpcMGEdOECqXr7CF7KNKiLK9rx8sHu4hi3+AM2Eec",
  server: false

# In test we don't send emails
config :thalia, Thalia.Mailer, adapter: Swoosh.Adapters.Test

# Disable swoosh api client as it is only required for production adapters
config :swoosh, :api_client, false

# Print only warnings and errors during test
config :logger, level: :warning

# Initialize plugs at runtime for faster test compilation
config :phoenix, :plug_init_mode, :runtime

# Enable helpful, but potentially expensive runtime checks
config :phoenix_live_view,
  enable_expensive_runtime_checks: true

# Sort query params output of verified routes for robust url comparisons
config :phoenix,
  sort_verified_routes_query_params: true
