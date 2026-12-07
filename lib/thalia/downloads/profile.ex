defmodule Thalia.Downloads.Profile do
  @moduledoc """
  A size a download can be made in. Renders as the API's `DownloadProfile`.

  A movie or episode becomes an MP4 (H.264, or HEVC copied as it is for `:high`, with AAC
  audio) scaled down to fit `max_width` x `max_height`, never up, its video under
  `video_bitrate` and its audio under `audio_bitrate` (for stereo; more channels get more). A
  stream already inside a profile's limits is copied, not encoded again.

  An audiobook becomes one M4B (AAC at `book_bitrate`, mono for `:low`), with its chapters
  and cover, whatever its parts were.
  """

  @type id :: :high | :medium | :low

  @type t :: %__MODULE__{
          id: id(),
          label: String.t(),
          max_width: pos_integer(),
          max_height: pos_integer(),
          video_bitrate: pos_integer(),
          audio_bitrate: pos_integer(),
          bytes_per_hour: pos_integer(),
          book_label: String.t(),
          book_bitrate: pos_integer(),
          book_channels: 1 | 2,
          book_bytes_per_hour: pos_integer()
        }

  # label: what to call it ("1080p"). bitrates are caps, in bits/s.
  # bytes_per_hour: about how big an hour of a movie or episode is, at most; book_ the same
  # for an audiobook.
  defstruct id: :medium,
            label: "",
            max_width: 0,
            max_height: 0,
            video_bitrate: 0,
            audio_bitrate: 0,
            bytes_per_hour: 0,
            book_label: "",
            book_bitrate: 0,
            book_channels: 2,
            book_bytes_per_hour: 0

  @ids [:high, :medium, :low]

  @doc "Every profile, largest first."
  @spec all() :: [t()]
  def all, do: Enum.map(@ids, &get!/1)

  @doc "The profile with this id (an atom, or its name as a string); nil for none."
  @spec get(atom() | String.t() | nil) :: t() | nil
  def get(id) when id in @ids, do: get!(id)

  def get(id) when is_binary(id),
    do: Enum.find_value(@ids, &(Atom.to_string(&1) == id && get!(&1)))

  def get(_id), do: nil

  defp get!(:high), do: build(:high, "1080p", 1920, 1080, 8_000_000, 192_000, 128_000, 2)
  defp get!(:medium), do: build(:medium, "720p", 1280, 720, 3_000_000, 128_000, 64_000, 2)
  defp get!(:low), do: build(:low, "480p", 854, 480, 1_200_000, 96_000, 32_000, 1)

  defp build(id, label, width, height, video, audio, book, book_channels) do
    %__MODULE__{
      id: id,
      label: label,
      max_width: width,
      max_height: height,
      video_bitrate: video,
      audio_bitrate: audio,
      bytes_per_hour: div((video + audio) * 3600, 8),
      book_label: "#{div(book, 1000)} kbps",
      book_bitrate: book,
      book_channels: book_channels,
      book_bytes_per_hour: div(book * 3600, 8)
    }
  end
end
