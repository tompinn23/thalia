defmodule Thalia.Scanner.Timer do
  @moduledoc """
  Scans libraries on a timer, for those with a `scan_interval_minutes`. A library's next
  timed scan is due one interval after its latest scan was queued, whatever started that
  one (an admin, a folder change, this timer), or after the library was added if it never
  was. So nothing needs saving: a restart picks up where it was, a scan that came due while
  the server was down starts at once, and a changed interval counts from the latest scan.

  Checks once a minute, so a scan may start up to a minute late. One already queued or
  running is left alone. `config :thalia, :timed_scans, false` turns the checks off.
  """
  use GenServer

  import Ecto.Query

  require Logger

  alias Thalia.Libraries.Scan
  alias Thalia.Media.Library
  alias Thalia.Repo
  alias Thalia.Scanner

  @check_every_ms :timer.minutes(1)

  @type timer :: %{library_id: integer(), next_scan_at: DateTime.t()}

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "Every library's next timed scan, soonest first."
  @spec timers() :: [timer()]
  def timers do
    from(l in Library,
      left_join: s in Scan,
      on: s.library_id == l.id,
      where: not is_nil(l.scan_interval_minutes),
      group_by: [l.id, l.scan_interval_minutes, l.created_at],
      select:
        {l.id, l.scan_interval_minutes, l.created_at, type(max(s.queued_at), :utc_datetime_usec)}
    )
    |> Repo.all()
    |> Enum.map(fn {id, minutes, created_at, last_queued_at} ->
      since = last_queued_at || created_at
      %{library_id: id, next_scan_at: DateTime.add(since, minutes, :minute)}
    end)
    |> Enum.sort_by(& &1.next_scan_at, DateTime)
  end

  @doc "Starts the timed scans that are due. Returns the libraries whose scan was queued."
  @spec start_due_scans() :: [integer()]
  def start_due_scans do
    now = DateTime.utc_now()

    for %{library_id: id, next_scan_at: due} <- timers(),
        DateTime.compare(due, now) != :gt,
        match?({:ok, _scan}, Scanner.start_scan(id)) do
      Logger.info("Timed scan of library #{id} queued")
      id
    end
  end

  @impl true
  def init(:ok) do
    if Application.get_env(:thalia, :timed_scans, true) do
      schedule()
      {:ok, nil}
    else
      :ignore
    end
  end

  @impl true
  def handle_info(:check, state) do
    start_due_scans()
    schedule()
    {:noreply, state}
  end

  defp schedule, do: Process.send_after(self(), :check, @check_every_ms)
end
