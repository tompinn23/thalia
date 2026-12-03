defmodule ThaliaWeb.ByteRange do
  @moduledoc """
  A `Range` header (RFC 9110 §14), for direct play: `bytes=0-499`, `bytes=500-`
  or `bytes=-500` (the last 500).

  Only single ranges are honoured: players ask for one at a time, and a request
  for several (multipart/byteranges) gets the whole file, which the RFC allows.
  So does a header that can't be parsed, or a range whose end is before its
  start.
  """

  @typedoc "What to send: `{first, last}` are byte offsets, both inclusive."
  @type t :: :whole | {:partial, non_neg_integer(), non_neg_integer()} | :unsatisfiable

  @spec parse(String.t() | nil, non_neg_integer()) :: t()
  def parse(nil, _size), do: :whole

  def parse(header, size) do
    case Regex.run(~r/\A\s*bytes\s*=\s*(\d{0,18})\s*-\s*(\d{0,18})\s*\z/i, header) do
      [_, "", ""] -> :whole
      [_, "", count] -> suffix(String.to_integer(count), size)
      [_, first, ""] -> from(String.to_integer(first), nil, size)
      [_, first, last] -> from(String.to_integer(first), String.to_integer(last), size)
      nil -> :whole
    end
  end

  # The last `count` bytes.
  defp suffix(0, _size), do: :unsatisfiable
  defp suffix(_count, 0), do: :unsatisfiable
  defp suffix(count, size), do: {:partial, max(size - count, 0), size - 1}

  # From `first` to `last`, or to the end when `last` is nil.
  defp from(first, last, _size) when is_integer(last) and last < first, do: :whole
  defp from(first, _last, size) when first >= size, do: :unsatisfiable
  defp from(first, nil, size), do: {:partial, first, size - 1}
  defp from(first, last, size), do: {:partial, first, min(last, size - 1)}
end
