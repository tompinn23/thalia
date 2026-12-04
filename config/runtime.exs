import Config

# config/runtime.exs is executed for all environments, including
# during releases. It is executed after compilation and before the
# system starts, so it is typically used to load production configuration
# and secrets from environment variables or elsewhere. Do not define
# any compile-time configuration in here, as it won't be applied.
# The block below contains prod specific runtime configuration.

# ## Using releases
#
# If you use `mix release`, you need to explicitly enable the server
# by passing the PHX_SERVER=true when you start it:
#
#     PHX_SERVER=true bin/thalia start
#
# Alternatively, you can use `mix phx.gen.release` to generate a `bin/server`
# script that automatically sets the env var above.
if System.get_env("PHX_SERVER") do
  config :thalia, ThaliaWeb.Endpoint, server: true
end

port = String.to_integer(System.get_env("PORT", "4000"))

config :thalia, ThaliaWeb.Endpoint, http: [port: port]

if config_env() == :dev do
  # Reload browser tabs when matching files change.
  config :thalia, ThaliaWeb.Endpoint,
    live_reload: [
      web_console_logger: true,
      patterns: [
        # Static assets, except user uploads
        ~r"priv/static/(?!uploads/).*\.(js|css|png|jpeg|jpg|gif|svg)$"E,
        # Gettext translations
        ~r"priv/gettext/.*\.po$"E,
        # Router, Controllers, LiveViews and LiveComponents
        ~r"lib/thalia_web/router\.ex$"E,
        ~r"lib/thalia_web/(controllers|live|components)/.*\.(ex|heex)$"E
      ]
    ]
end

# mdns_lite has no Windows support (its responders crash there), and Windows is only for
# development: no sockets, and no announcement.
if match?({:win32, _}, :os.type()) do
  config :mdns_lite, skip_udp: true
  config :thalia, :discovery, enabled: false
  config :thalia, :locked_settings, ["discovery.enabled"]
end

# The OAuth issuer: the name tokens are issued under, the same whichever address a client uses
# (Thalia.Server.endpoints/0 lists those). THALIA_ISSUER, plain HTTP or HTTPS (TLS is a proxy's
# job, if any); this machine's name when it isn't set. Changing it signs every app out. Tests set
# their own in config/test.exs.
issuer =
  System.get_env("THALIA_ISSUER") ||
    (
      {:ok, hostname} = :inet.gethostname()
      "http://#{hostname}:#{port}"
    )

if config_env() != :test do
  config :thalia, ThaliaWeb.OAuth, issuer: issuer
end

if config_env() == :prod do
  database_path =
    System.get_env("DATABASE_PATH") ||
      raise """
      environment variable DATABASE_PATH is missing.
      For example: /etc/thalia/thalia.db
      """

  config :thalia,
         :data_dir,
         System.get_env("DATA_DIR", Path.join(Path.dirname(database_path), "data"))

  # The ffmpeg build native/ffmpeg/cli/fetch-cli.sh unpacks, with its ffmpeg-cli.properties
  # beside it (Thalia.FFmpeg checks the executable against it).
  config :thalia,
         :ffmpeg,
         System.get_env("FFMPEG_PATH") ||
           raise("""
           environment variable FFMPEG_PATH is missing.
           For example: /opt/thalia/ffmpeg/ffmpeg (native/ffmpeg/cli/fetch-cli.sh linux-x86_64 makes it)
           """)

  config :thalia, Thalia.Repo,
    database: database_path,
    pool_size: String.to_integer(System.get_env("POOL_SIZE") || "5")

  # The secret key base is used to sign/encrypt cookies and other secrets.
  # A default value is used in config/dev.exs and config/test.exs but you
  # want to use a different value for prod and you most likely don't want
  # to check this value into version control, so we use an environment
  # variable instead.
  secret_key_base =
    System.get_env("SECRET_KEY_BASE") ||
      raise """
      environment variable SECRET_KEY_BASE is missing.
      You can generate one by calling: mix phx.gen.secret
      """

  public_url = URI.parse(issuer)

  config :thalia, :dns_cluster_query, System.get_env("DNS_CLUSTER_QUERY")

  # The address Thalia listens on, separate from the public one above: "::" (the default) is
  # every interface, IPv4 and IPv6; "127.0.0.1" or "::1" only this machine, for a proxy in front.
  listen_address = System.get_env("LISTEN_ADDRESS", "::")

  listen_ip =
    case :inet.parse_strict_address(String.to_charlist(listen_address)) do
      {:ok, ip} ->
        ip

      {:error, :einval} ->
        raise """
        environment variable LISTEN_ADDRESS is #{inspect(listen_address)}, which isn't an IP
        address. For example: :: (every interface), 127.0.0.1 or ::1 (this machine only)
        """
    end

  config :thalia, ThaliaWeb.Endpoint,
    url: [host: public_url.host, port: public_url.port, scheme: public_url.scheme],
    http: [ip: listen_ip],
    # The web UI talks to the address it was served from, whichever of the server's that is.
    check_origin: {ThaliaWeb.Origin, :allowed?, []},
    secret_key_base: secret_key_base

  # ## SSL Support
  #
  # To get SSL working, you will need to add the `https` key
  # to your endpoint configuration:
  #
  #     config :thalia, ThaliaWeb.Endpoint,
  #       https: [
  #         ...,
  #         port: 443,
  #         cipher_suite: :strong,
  #         keyfile: System.get_env("SOME_APP_SSL_KEY_PATH"),
  #         certfile: System.get_env("SOME_APP_SSL_CERT_PATH")
  #       ]
  #
  # The `cipher_suite` is set to `:strong` to support only the
  # latest and more secure SSL ciphers. This means old browsers
  # and clients may not be supported. You can set it to
  # `:compatible` for wider support.
  #
  # `:keyfile` and `:certfile` expect an absolute path to the key
  # and cert in disk or a relative path inside priv, for example
  # "priv/ssl/server.key". For all supported SSL configuration
  # options, see https://plug.hexdocs.pm/Plug.SSL.html#configure/1
  #
  # We also recommend setting `force_ssl` in your config/prod.exs,
  # ensuring no data is ever sent via http, always redirecting to https:
  #
  #     config :thalia, ThaliaWeb.Endpoint,
  #       force_ssl: [hsts: true]
  #
  # Check `Plug.SSL` for all available options in `force_ssl`.

  # ## Configuring the mailer
  #
  # In production you need to configure the mailer to use a different adapter.
  # Here is an example configuration for Mailgun:
  #
  #     config :thalia, Thalia.Mailer,
  #       adapter: Swoosh.Adapters.Mailgun,
  #       api_key: System.get_env("MAILGUN_API_KEY"),
  #       domain: System.get_env("MAILGUN_DOMAIN")
  #
  # Most non-SMTP adapters require an API client. Swoosh supports Req, Hackney,
  # and Finch out-of-the-box. This configuration is typically done at
  # compile-time in your config/prod.exs:
  #
  #     config :swoosh, :api_client, Swoosh.ApiClient.Req
  #
  # See https://swoosh.hexdocs.pm/Swoosh.html#module-installation for details.
end
