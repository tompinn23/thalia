defmodule Thalia.NowPlaying do
  @moduledoc """
  Who is playing what, for the admin Playback page (`Thalia.Server.now_playing/1`). A player is
  known from the playback request that started it (`Thalia.Media.start_playback/3`) and the
  progress reports it sends while it plays (`Thalia.Media.report_progress/3`): direct play is a
  plain file download, so nothing else says it's still there.

  A player that hasn't reported for #{30} s is paused, and after two minutes it's gone. Kept in
  this process's memory: a restart forgets everyone, and they reappear with their next start.
  """
  use GenServer

  alias Thalia.Playback.Decision

  @gone_after_ms :timer.minutes(2)
  # Players report every few seconds while playing, so a quieter one is paused.
  @paused_after_ms :timer.seconds(30)

  @typedoc """
  One player. `id` stays the same through seeks and track changes on the same file; `session`
  is the HLS session of a remux or transcode, nil for direct play; `position_ms` is nil before
  the first report. Times are in system milliseconds.
  """
  @type entry :: %{
          id: String.t(),
          user_id: integer(),
          item_id: integer(),
          device: String.t() | nil,
          decision: Decision.t(),
          session: String.t() | nil,
          started_at: integer(),
          last_seen_at: integer(),
          position_ms: non_neg_integer() | nil
        }

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "A playback request was answered with something to play."
  @spec started(integer(), integer(), String.t() | nil, Decision.t(), String.t() | nil) :: :ok
  def started(user_id, item_id, device, %Decision{} = decision, session),
    do: GenServer.cast(__MODULE__, {:started, user_id, item_id, device, decision, session, now()})

  @doc "A progress report: the player is there, and here. A player that never started isn't added."
  @spec progress(integer(), integer(), non_neg_integer()) :: :ok
  def progress(user_id, item_id, position_ms),
    do: GenServer.cast(__MODULE__, {:progress, user_id, item_id, position_ms, now()})

  @doc "Players seen in the last two minutes, the longest playing first."
  @spec active() :: [entry()]
  def active, do: GenServer.call(__MODULE__, {:active, now()})

  @doc "Whether a player is paused: no report for a while."
  @spec paused?(entry()) :: boolean()
  def paused?(entry), do: now() - entry.last_seen_at > @paused_after_ms

  @impl true
  def init(:ok), do: {:ok, %{}}

  # entries: {user_id, item_id} => entry
  @impl true
  def handle_cast({:started, user_id, item_id, device, decision, session, now}, entries) do
    key = {user_id, item_id}
    before = entries[key]
    # A seek or track change on the same file carries on the same play.
    same =
      before != nil and before.decision.file_id == decision.file_id and
        now - before.last_seen_at <= @gone_after_ms

    entry = %{
      id: if(same, do: before.id, else: Ecto.UUID.generate()),
      user_id: user_id,
      item_id: item_id,
      device: device,
      decision: decision,
      session: session,
      started_at: if(same, do: before.started_at, else: now),
      last_seen_at: now,
      position_ms: if(same, do: before.position_ms, else: nil)
    }

    {:noreply, Map.put(entries, key, entry)}
  end

  def handle_cast({:progress, user_id, item_id, position_ms, now}, entries) do
    case entries do
      %{{^user_id, ^item_id} => entry} ->
        {:noreply,
         Map.put(entries, {user_id, item_id}, %{
           entry
           | last_seen_at: now,
             position_ms: position_ms
         })}

      _unknown ->
        {:noreply, entries}
    end
  end

  @impl true
  def handle_call({:active, now}, _from, entries) do
    entries =
      Map.reject(entries, fn {_key, entry} -> now - entry.last_seen_at > @gone_after_ms end)

    {:reply, entries |> Map.values() |> Enum.sort_by(&{&1.started_at, &1.id}), entries}
  end

  defp now, do: System.system_time(:millisecond)
end
