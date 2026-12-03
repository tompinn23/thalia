defmodule Thalia.Subtitles.Text do
  @moduledoc """
  A subtitle file's text as UTF-8. Subtitle files next to the media come in whatever encoding
  their author's editor used: by their byte order mark if they have one, else UTF-8 if they
  are valid UTF-8, else Windows-1252 (what most older European subtitles are, and which never
  fails to decode).
  """

  # Windows-1252's 0x80-0x9F, where it differs from Latin-1 (whose C1 controls those are).
  # The five unassigned bytes stay as Latin-1 has them.
  @cp1252 %{
    0x80 => 0x20AC,
    0x82 => 0x201A,
    0x83 => 0x0192,
    0x84 => 0x201E,
    0x85 => 0x2026,
    0x86 => 0x2020,
    0x87 => 0x2021,
    0x88 => 0x02C6,
    0x89 => 0x2030,
    0x8A => 0x0160,
    0x8B => 0x2039,
    0x8C => 0x0152,
    0x8E => 0x017D,
    0x91 => 0x2018,
    0x92 => 0x2019,
    0x93 => 0x201C,
    0x94 => 0x201D,
    0x95 => 0x2022,
    0x96 => 0x2013,
    0x97 => 0x2014,
    0x98 => 0x02DC,
    0x99 => 0x2122,
    0x9A => 0x0161,
    0x9B => 0x203A,
    0x9C => 0x0153,
    0x9E => 0x017E,
    0x9F => 0x0178
  }

  @doc "The bytes as UTF-8 text, without a byte order mark."
  @spec decode(binary()) :: String.t()
  def decode(<<0xEF, 0xBB, 0xBF, rest::binary>>), do: rest
  def decode(<<0xFF, 0xFE, rest::binary>>), do: utf16(rest, :little)
  def decode(<<0xFE, 0xFF, rest::binary>>), do: utf16(rest, :big)

  def decode(bytes) do
    if String.valid?(bytes),
      do: bytes,
      else: for(<<byte <- bytes>>, into: "", do: <<Map.get(@cp1252, byte, byte)::utf8>>)
  end

  defp utf16(bytes, endian) do
    case :unicode.characters_to_binary(bytes, {:utf16, endian}, :utf8) do
      text when is_binary(text) ->
        text

      {_error, _decoded, _rest} ->
        raise ArgumentError, "not UTF-16 (#{endian} endian) after its byte order mark"
    end
  end
end
