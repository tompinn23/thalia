defmodule Thalia.Application do
  # See https://elixir.hexdocs.pm/Application.html
  # for more information on OTP Applications
  @moduledoc false

  use Application

  @impl true
  def start(_type, _args) do
    # The log file the admin Logs page reads, from the first thing the app logs.
    :ok = Thalia.Logs.attach()

    # Before the session supervisor starts: no session exists yet, so all of it is left over.
    Thalia.Transcode.sweep()

    children = [
      ThaliaWeb.Telemetry,
      Thalia.Repo,
      {Ecto.Migrator,
       repos: Application.fetch_env!(:thalia, :ecto_repos), skip: skip_migrations?()},
      # calliope's apps sign in on every server, a fresh one too: after the migrations, before
      # the endpoint serves anything.
      %{
        id: :built_in_clients,
        start: {__MODULE__, :ensure_built_in_clients, []},
        restart: :temporary
      },
      # Admins' saved settings over the config, before anything reads them.
      %{
        id: :server_settings,
        start: {Thalia.Server.Settings, :apply_saved, []},
        restart: :temporary
      },
      # Prints the setup token when there are no accounts: after the migrations, too.
      Thalia.Setup,
      {DNSCluster, query: Application.get_env(:thalia, :dns_cluster_query) || :ignore},
      {Phoenix.PubSub, name: Thalia.PubSub},
      # Probes media files in a pool of separate VMs, so an FFmpeg crash can't take this one down.
      {Thalia.Probe.Worker, name: Thalia.Probe.Worker},
      {Task.Supervisor, name: Thalia.ScanSupervisor},
      Thalia.Scanner,
      # Starts libraries' timed scans
      Thalia.Scanner.Timer,
      # Admins' "refresh metadata"
      Thalia.Metadata.Refresher,
      # Makes trickplay thumbnails in the background
      Thalia.Trickplay.Queue,
      # Finds intros and credits in the background
      Thalia.Segments.Queue,
      # Makes chapter pictures in the background, as their files are first played
      {Task.Supervisor, name: Thalia.ChapterImages.Tasks},
      Thalia.ChapterImages.Queue,
      # HLS sessions (remuxes and transcodes), one process each, found by id
      {Registry, keys: :unique, name: Thalia.Transcode.Registry},
      # What ffmpeg and the GPU can do here, probed once
      Thalia.Transcode.Capabilities,
      {DynamicSupervisor, name: Thalia.Transcode.Sessions, strategy: :one_for_one},
      # Makes downloads (offline copies) in the background, one task each
      {Task.Supervisor, name: Thalia.Downloads.Tasks},
      Thalia.Downloads.Queue,
      # Who is playing what, for the admin Playback page
      Thalia.NowPlaying,
      # Extracts and converts subtitles, one job per file at a time
      {Task.Supervisor, name: Thalia.Subtitles.Tasks},
      Thalia.Subtitles.Jobs,
      # Start to serve requests, typically the last entry
      ThaliaWeb.Endpoint
    ]

    # See https://elixir.hexdocs.pm/Supervisor.html
    # for other strategies and supported options
    opts = [strategy: :one_for_one, name: Thalia.Supervisor]

    with {:ok, _pid} = started <- Supervisor.start_link(children, opts) do
      # Once the endpoint is serving: an app that finds the server can reach it.
      :ok = Thalia.Discovery.announce()
      started
    end
  end

  @doc false
  # A child that runs once while the app starts, then isn't kept.
  def ensure_built_in_clients do
    Thalia.Apps.ensure_built_in_clients()
    :ignore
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
