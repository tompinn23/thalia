defmodule Thalia.Application do
  # See https://elixir.hexdocs.pm/Application.html
  # for more information on OTP Applications
  @moduledoc false

  use Application

  @impl true
  def start(_type, _args) do
    children = [
      ThaliaWeb.Telemetry,
      Thalia.Repo,
      {Ecto.Migrator,
       repos: Application.fetch_env!(:thalia, :ecto_repos), skip: skip_migrations?()},
      {DNSCluster, query: Application.get_env(:thalia, :dns_cluster_query) || :ignore},
      {Phoenix.PubSub, name: Thalia.PubSub},
      # Probes media files in a separate VM, so an FFmpeg crash can't take this one down.
      {Thalia.Probe.Worker, name: Thalia.Probe.Worker},
      # Start a worker by calling: Thalia.Worker.start_link(arg)
      # {Thalia.Worker, arg},
      # Start to serve requests, typically the last entry
      ThaliaWeb.Endpoint
    ]

    # See https://elixir.hexdocs.pm/Supervisor.html
    # for other strategies and supported options
    opts = [strategy: :one_for_one, name: Thalia.Supervisor]
    Supervisor.start_link(children, opts)
  end

  # Tell Phoenix to update the endpoint configuration
  # whenever the application is updated.
  @impl true
  def config_change(changed, _new, removed) do
    ThaliaWeb.Endpoint.config_change(changed, removed)
    :ok
  end

  defp skip_migrations?() do
    # By default, sqlite migrations are run when using a release
    System.get_env("RELEASE_NAME") == nil
  end
end
