defmodule Thalia.Server.Playing do
  @moduledoc """
  One player that is playing something now, for the admin Playback page.
  Renders as an entry of the API's `NowPlaying` (the `Playing` schema).

    * `id` - a UUID that stays the same through seeks and track changes
    * `device` - `name` from its `Thalia.Media.Device`
    * `reasons` - why it isn't direct play, cheapest problem first
    * `session` - the HLS session of a remux or transcode; nil for direct play
    * `last_seen_at` - its last request or progress report
    * `position_ms` - the last position it reported; nil before the first report
    * `video`, `audio` - `%{codec: "h264", copy: true}`: what the device receives,
      and whether it's passed through as stored (`copy: false` is re-encoded)
    * `subtitle` - how the chosen subtitle is delivered, as `Thalia.Media.SubtitleTrack.delivery`
  """

  alias Thalia.Media.Item

  @type track :: %{codec: String.t(), copy: boolean()}

  @type t :: %__MODULE__{
          id: String.t(),
          user_id: integer(),
          username: String.t() | nil,
          item: Item.t(),
          show_title: String.t() | nil,
          file_id: integer(),
          device: String.t() | nil,
          method: :direct | :remux | :transcode,
          reasons: [String.t()],
          session: String.t() | nil,
          state: :playing | :paused,
          started_at: DateTime.t() | nil,
          last_seen_at: DateTime.t() | nil,
          position_ms: non_neg_integer() | nil,
          video: track() | nil,
          audio: track() | nil,
          subtitle: :external | :convert | :burn | :none | nil
        }

  defstruct id: nil,
            user_id: nil,
            username: nil,
            item: nil,
            show_title: nil,
            file_id: nil,
            device: nil,
            method: :direct,
            reasons: [],
            session: nil,
            state: :playing,
            started_at: nil,
            last_seen_at: nil,
            position_ms: nil,
            video: nil,
            audio: nil,
            subtitle: nil
end
