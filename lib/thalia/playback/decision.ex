defmodule Thalia.Playback.Decision do
  @moduledoc """
  How one file plays on one device, made by `Thalia.Playback.Decider`.

  Methods in order of cost:

    * `:direct` - the file as stored
    * `:remux` - the video copied into HLS segments; the audio may still be converted
    * `:transcode` - the video re-encoded (or, for a file without video, the audio)
    * `:unplayable` - nothing the device can play; `reasons` says why

  Fields:

    * `container` - for `:direct`, the file's container (`:mkv`, `:mp4` ...);
      when streamed, the HLS segment format (`:fmp4`, `:ts`); nil when unplayable
    * `video`, `audio` - nil when the file has none, or it can't be delivered
    * `subtitle` - nil when none was asked for or preferred
    * `max_bitrate` - the most the whole stream may take, in bits/s; nil for no limit
    * `reasons` - why it isn't direct play, cheapest problem first; for direct
      play, only what it plays without (a subtitle it can't show)
  """

  alias Thalia.Playback.{Subtitle, Track}

  @type method :: :direct | :remux | :transcode | :unplayable

  @type t :: %__MODULE__{
          method: method(),
          file_id: integer(),
          container: :mkv | :mp4 | :webm | :mov | :ts | :avi | :fmp4 | nil,
          video: Track.t() | nil,
          audio: Track.t() | nil,
          subtitle: Subtitle.t() | nil,
          max_bitrate: pos_integer() | nil,
          reasons: [String.t()]
        }

  @enforce_keys [:method, :file_id]
  @doc """
  One line for the log: the method, container, each track and what happens to it, and the
  bitrate limit. `Thalia.Media.start_playback/3` logs the reasons beside it.
  """
  @spec describe(t()) :: String.t()
  def describe(%__MODULE__{} = d) do
    [
      "#{d.method}#{d.container && " as #{d.container}"}",
      "video #{track(d.video)}",
      "audio #{track(d.audio)}",
      "subtitle #{subtitle(d.subtitle)}",
      "max bitrate #{if d.max_bitrate, do: "#{Float.round(d.max_bitrate / 1_000_000, 1)} Mb/s", else: "none"}"
    ]
    |> Enum.join(", ")
  end

  defp track(nil), do: "none"
  defp track(%Track{copy: true} = t), do: "#{t.stream_index} copied (#{t.codec})"

  defp track(%Track{} = t),
    do: "#{t.stream_index} encoded to #{t.codec} within #{inspect(t.target || %{})}"

  defp subtitle(nil), do: "none"

  defp subtitle(%Subtitle{} = s),
    do: "#{s.stream_index} #{s.delivery}#{s.codec && " as #{s.codec}"}"

  defstruct [
    :method,
    :file_id,
    container: nil,
    video: nil,
    audio: nil,
    subtitle: nil,
    max_bitrate: nil,
    reasons: []
  ]
end
