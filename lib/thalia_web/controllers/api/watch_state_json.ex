defmodule ThaliaWeb.API.WatchStateJSON do
  @moduledoc "Renders `Thalia.Media.WatchState` as the API's `WatchState`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Media.WatchState

  # The spec requires `watch` on every item, so "not loaded" renders as
  # "never watched" rather than null.
  def data(nil), do: data(%WatchState{})

  def data(%WatchState{} = watch) do
    %{
      positionMs: watch.position_ms,
      played: watch.played,
      playCount: watch.play_count,
      lastPlayedAt: datetime(watch.last_played_at),
      unplayedCount: watch.unplayed_count
    }
  end
end
