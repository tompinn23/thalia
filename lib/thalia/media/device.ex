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

  @positive_integers ~w(maxLevel maxBitDepth maxWidth maxHeight maxChannels maxSampleRate maxBitrate)
  @codec_limits @positive_integers ++ ~w(profiles dynamicRange maxFrameRate interlaced)
  @dynamic_ranges ~w(SDR HDR10 HLG DOLBY_VISION DOLBY_VISION_HDR10 DOLBY_VISION_HLG DOLBY_VISION_SDR)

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
    Enum.flat_map(codecs, fn
      {name, limits} when is_map(limits) ->
        Enum.flat_map(limits, fn {key, value} ->
          case limit_error(key, value) do
            nil -> []
            message -> [codecs: "#{name} #{key} #{message}"]
          end
        end)

      {name, _limits} ->
        [codecs: "#{name}'s limits must be a map of #{Enum.join(@codec_limits, ", ")}"]
    end)
  end

  # Why a codec limit is invalid; nil when it's fine. Leaving a limit out means
  # no limit, so an empty list (which would allow nothing) is refused.
  defp limit_error(key, value) when key in @positive_integers do
    if !(is_integer(value) and value > 0), do: "must be a positive integer"
  end

  defp limit_error("maxFrameRate", value) do
    if !(is_number(value) and value > 0), do: "must be a positive number"
  end

  defp limit_error("interlaced", value) do
    if !is_boolean(value), do: "must be true or false"
  end

  defp limit_error("profiles", value) do
    if !(is_list(value) and value != [] and Enum.all?(value, &is_binary/1)),
      do: "must be a non-empty list of profile names; leave it out for no limit"
  end

  defp limit_error("dynamicRange", value) do
    if !(is_list(value) and value != [] and Enum.all?(value, &(&1 in @dynamic_ranges))),
      do:
        "must be a non-empty list of #{Enum.join(@dynamic_ranges, ", ")}; leave it out for no limit"
  end

  defp limit_error(_key, _value), do: "is not a codec limit (#{Enum.join(@codec_limits, ", ")})"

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
