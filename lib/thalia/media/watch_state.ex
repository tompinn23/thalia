defmodule Thalia.Media.WatchState do
  @moduledoc """
  One user's progress through an item; for shows and seasons, rolled up from
  their episodes. Renders as the API's `WatchState` schema.
  """

  @type t :: %__MODULE__{
          position_ms: non_neg_integer(),
          played: boolean(),
          play_count: non_neg_integer(),
          last_played_at: DateTime.t() | nil,
          unplayed_count: non_neg_integer() | nil
        }

  # position_ms: where to resume; 0 = from the start (always 0 for shows and seasons).
  # played: finished at least once or marked played (movies/episodes); every episode played (shows/seasons).
  # play_count: times finished; for shows and seasons the total over their episodes.
  # unplayed_count: shows and seasons only, episodes not yet played.
  defstruct position_ms: 0,
            played: false,
            play_count: 0,
            last_played_at: nil,
            unplayed_count: nil
end
