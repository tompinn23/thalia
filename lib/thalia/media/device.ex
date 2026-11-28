defmodule Thalia.Media.Device do
  @moduledoc """
  What a device can play, sent with every playback request. The API's `Device`
  schema. It is strict: a codec or container the device doesn't list is
  unsupported, never assumed to work (a forgotten codec costs a transcode, not
  a black screen).

    * `codecs` - the codecs it decodes, keyed by FFmpeg name (the same names
      `Thalia.Media.MediaStream` uses), each with optional limits:
      `%{"h264" => %{"profiles" => ["main", "high"], "maxLevel" => 52}, "opus" => %{}}`.
      `%{}` means "supported, no limits". The limits keep the spec's `Codec` names.
    * `direct_play` - containers it opens as plain files, with the codecs it
      plays inside each: `[%{"container" => "mp4", "codecs" => ["h264", "aac"]}]`
    * `streaming` - what it takes when the server remuxes or transcodes:
      `%{"protocol" => "hls", "segments" => ["fmp4"], "codecs" => ["h264", "aac"]}`;
      nil means direct play only
    * `subtitles` - `%{"convert" => true, "burn" => true}`: what the server may do
      with subtitles the device can't render itself

  `direct_play`, `streaming` and `subtitles` are cast into
  `Thalia.Media.Device.DirectPlayOption`, `Thalia.Media.Device.Streaming` and
  `Thalia.Media.Device.Subtitles`; every codec they name must be in `codecs`.

  It's an embedded schema so the playback request can be cast and validated from
  params, whether they come from the player hook or (later) the JSON API.
  """
  use Ecto.Schema
  import Ecto.Changeset

  alias Thalia.Media.Device.{DirectPlayOption, Streaming, Subtitles}

  @typedoc "Limits on one codec, keyed by the spec's `Codec` names (`\"maxLevel\"` ...)."
  @type codec_limits :: %{
          optional(String.t()) => String.t() | number() | boolean() | [String.t()]
        }

  @type t :: %__MODULE__{
          name: String.t() | nil,
          codecs: %{String.t() => codec_limits()},
          direct_play: [DirectPlayOption.t()],
          streaming: Streaming.t() | nil,
          subtitles: Subtitles.t() | nil
        }

  @primary_key false
  embedded_schema do
    field :name, :string
    field :codecs, :map, default: %{}
    embeds_many :direct_play, DirectPlayOption
    embeds_one :streaming, Streaming
    embeds_one :subtitles, Subtitles
  end

  @codec_limits ~w(profiles maxLevel maxBitDepth dynamicRange maxWidth maxHeight
                   maxFrameRate interlaced maxChannels maxSampleRate maxBitrate)

  def changeset(device, attrs) do
    device
    |> cast(attrs, [:name, :codecs])
    |> validate_required([:codecs])
    |> validate_change(:codecs, &validate_codecs/2)
    |> cast_embed(:direct_play)
    |> cast_embed(:streaming)
    |> cast_embed(:subtitles)
    |> validate_codecs_listed()
  end

  defp validate_codecs(:codecs, codecs) do
    if Enum.all?(codecs, fn {_name, limits} ->
         is_map(limits) and Enum.all?(Map.keys(limits), &(&1 in @codec_limits))
       end),
       do: [],
       else: [codecs: "each codec's limits must be a map of #{Enum.join(@codec_limits, ", ")}"]
  end

  # Every codec in direct_play and streaming must be a key of codecs. Only
  # checked once the rest is valid, so the embeds' codecs are lists.
  defp validate_codecs_listed(%Ecto.Changeset{valid?: false} = changeset), do: changeset

  defp validate_codecs_listed(changeset) do
    codecs = get_field(changeset, :codecs)
    streaming = get_field(changeset, :streaming)

    used =
      Enum.flat_map(get_field(changeset, :direct_play), & &1.codecs) ++
        if(streaming, do: streaming.codecs, else: [])

    case Enum.reject(Enum.uniq(used), &Map.has_key?(codecs, &1)) do
      [] -> changeset
      missing -> add_error(changeset, :codecs, "must list #{Enum.join(missing, ", ")}")
    end
  end
end
