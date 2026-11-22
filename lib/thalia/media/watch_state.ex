defmodule Thalia.Media.WatchState do
  @moduledoc """
  One user's progress through an item. For shows and seasons it is rolled up
  from their episodes.
  """

  @type t :: %__MODULE__{
          position_ms: non_neg_integer(),
          played: boolean(),
          play_count: non_neg_integer(),
          last_played_at: DateTime.t() | nil,
          unplayed_count: non_neg_integer() | nil
        }

  # position_ms: where to resume; 0 = from the start (always 0 for shows/seasons).
  # played: finished at least once (movies/episodes), every episode played (shows/seasons).
  # unplayed_count: shows and seasons only, episodes not yet played.
  defstruct position_ms: 0,
            played: false,
            play_count: 0,
            last_played_at: nil,
            unplayed_count: nil
end
