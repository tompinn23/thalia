defmodule Thalia.Segments.Matcher do
  @moduledoc """
  Compares chromaprint fingerprints: 32-bit items, one per `item_ms/0` of audio, as ffmpeg's
  chromaprint muxer writes them raw. Two episodes' intros are the longest stretch their
  fingerprints share.
  """

  alias Thalia.Segments.Matcher.NIF

  # Matches nothing: c_src/thalia_fingerprint.c's SILENT
  @silent 0x7FFFFFFF
  # Equal items in a row, from this many: silence or a held note, which every episode shares
  @silence_run 4

  @type match :: %{
          a_start: non_neg_integer(),
          a_end: non_neg_integer(),
          b_start: non_neg_integer(),
          b_end: non_neg_integer(),
          quality: float()
        }

  @doc "How much audio one item covers: chromaprint's default, 1365 samples at 11025 Hz."
  @spec item_ms() :: float()
  def item_ms, do: 1365 * 1000 / 11025

  @doc "The fingerprint with runs of equal items (silence) made to match nothing."
  @spec without_silence(binary()) :: binary()
  def without_silence(items) do
    for(<<item::little-32 <- items>>, do: item)
    |> Enum.chunk_by(& &1)
    |> Enum.map(fn run ->
      item = if length(run) >= @silence_run, do: @silent, else: hd(run)
      :binary.copy(<<item::little-32>>, length(run))
    end)
    |> IO.iodata_to_binary()
  end

  @doc """
  The longest stretch `a` and `b` share, at least `min_items` long, with `b` shifted against
  `a` by up to `max_shift` items. Indexes are items, ends inclusive; `quality` is the share of
  the stretch's items that matched.
  """
  @spec longest_shared(binary(), binary(), non_neg_integer(), pos_integer()) :: match() | nil
  def longest_shared(a, b, max_shift, min_items) do
    case NIF.longest_shared(a, b, max_shift, min_items) do
      nil ->
        nil

      {a_start, a_end, b_start, b_end, matched} ->
        %{
          a_start: a_start,
          a_end: a_end,
          b_start: b_start,
          b_end: b_end,
          quality: matched / (a_end - a_start + 1)
        }
    end
  end
end
