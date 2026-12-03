defmodule Thalia.Transcode.CodecLevels do
  @moduledoc """
  The smallest level a stream needs, from its size, frame rate and bitrate. Levels are counted
  in tenths (41 is level 4.1) for both codecs; HEVC's raw level_idc is three times that (123).
  """

  # H.264 Table A-1: level, MaxMBPS (macroblocks/s), MaxFS (macroblocks), MaxBR (kbit/s, Baseline/Main).
  @h264 [
    {10, 1485, 99, 64},
    {11, 3000, 396, 192},
    {12, 6000, 396, 384},
    {13, 11880, 396, 768},
    {20, 11880, 396, 2000},
    {21, 19800, 792, 4000},
    {22, 20250, 1620, 4000},
    {30, 40500, 1620, 10000},
    {31, 108_000, 3600, 14000},
    {32, 216_000, 5120, 20000},
    {40, 245_760, 8192, 20000},
    {41, 245_760, 8192, 50000},
    {42, 522_240, 8704, 50000},
    {50, 589_824, 22080, 135_000},
    {51, 983_040, 36864, 240_000},
    {52, 2_073_600, 36864, 240_000},
    {60, 4_177_920, 139_264, 240_000},
    {61, 8_355_840, 139_264, 480_000},
    {62, 16_711_680, 139_264, 800_000}
  ]
  # High profile may carry 1.25 times MaxBR.
  @h264_high_br 1.25

  # HEVC Table A.8, Main tier: level, MaxLumaPs (samples), MaxLumaSr (samples/s), MaxBR (kbit/s).
  @hevc [
    {10, 36864, 552_960, 128},
    {20, 122_880, 3_686_400, 1500},
    {21, 245_760, 7_372_800, 3000},
    {30, 552_960, 16_588_800, 6000},
    {31, 983_040, 33_177_600, 10000},
    {40, 2_228_224, 66_846_720, 12000},
    {41, 2_228_224, 133_693_440, 20000},
    {50, 8_912_896, 267_386_880, 25000},
    {51, 8_912_896, 534_773_760, 40000},
    {52, 8_912_896, 1_069_547_520, 60000},
    {60, 35_651_584, 1_069_547_520, 60000},
    {61, 35_651_584, 2_139_095_040, 120_000},
    {62, 35_651_584, 4_278_190_080, 240_000}
  ]

  @doc """
  For H.264 High profile. `bitrate` is the peak in bits/s; nil when unknown (a fixed quality),
  which only size and rate decide.
  """
  @spec h264(pos_integer(), pos_integer(), number(), pos_integer() | nil) :: pos_integer()
  def h264(width, height, fps, bitrate) do
    frame = ceil_div(width, 16) * ceil_div(height, 16)

    Enum.find_value(@h264, 62, fn {level, max_mbps, max_fs, max_br} ->
      if frame <= max_fs and frame * fps <= max_mbps and fits?(bitrate, max_br * @h264_high_br),
        do: level
    end)
  end

  @doc "For HEVC Main and Main 10, Main tier."
  @spec hevc(pos_integer(), pos_integer(), number(), pos_integer() | nil) :: pos_integer()
  def hevc(width, height, fps, bitrate) do
    picture = width * height

    Enum.find_value(@hevc, 62, fn {level, max_ps, max_sr, max_br} ->
      # neither side may exceed sqrt(MaxLumaPs * 8)
      side = :math.sqrt(max_ps * 8)

      if picture <= max_ps and width <= side and height <= side and picture * fps <= max_sr and
           fits?(bitrate, max_br),
         do: level
    end)
  end

  @doc "The level as encoders name it: `4.1`, and `5` rather than `5.0`."
  @spec name(pos_integer()) :: String.t()
  def name(level) when rem(level, 10) == 0, do: Integer.to_string(div(level, 10))
  def name(level), do: "#{div(level, 10)}.#{rem(level, 10)}"

  defp fits?(nil, _max_kbps), do: true
  defp fits?(bitrate, max_kbps), do: bitrate <= max_kbps * 1000

  defp ceil_div(a, b), do: div(a + b - 1, b)
end
