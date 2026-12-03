defmodule Thalia.Transcode.Segmenting do
  @moduledoc """
  Where an HLS session's segments are cut. The playlist and every ffmpeg run must agree,
  whichever segment a run starts from, so the rules live here and both use them:

    * Copied video can only be cut at its own keyframes, so a remux cuts at every one.
    * Encoded video (and audio only) is cut on a fixed grid, with a keyframe forced on each line.
    * A run seeks to its first segment's boundary and offsets its output by the same amount,
      so timestamps are file time and segments from different runs line up.

  Cut segments are what ffmpeg writes (`<n>.m4s` or `<n>.ts`). For a remux the playlist joins
  runs of short ones into segments of at least `min_remux_segment_ms/0` (see `group_starts/2`),
  since some files have bursts of keyframes a player would fetch as a flurry of tiny segments.
  """

  @segment_seconds 6
  # A copy starts from the keyframe the demuxer lands on and keeps all of it, so the seek must
  # land exactly on the boundary's keyframe. ffmpeg moves an input -ss back by 3/23 s (130.4 ms)
  # when a video stream has B-frames and the container doesn't seek by presentation time
  # (Matroska, for one): aimed just past the boundary, such a seek lands on the keyframe before,
  # and the run writes the previous segment's content under this segment's number. Aiming this
  # far past it lands on the boundary either way, while the next keyframe is further off.
  @copy_seek_past_ms 131
  # With keyframes closer than that, aim just past the boundary instead.
  @copy_seek_past_close_ms 1
  @min_remux_segment_ms 2_000

  @doc "Seconds between the cuts of encoded video."
  def segment_seconds, do: @segment_seconds

  @doc "The shortest segment a remux's playlist offers, in ms."
  def min_remux_segment_ms, do: @min_remux_segment_ms

  @doc "Segment starts for copied video: each keyframe, the first segment starting at 0."
  @spec keyframe_boundaries([non_neg_integer()]) :: [non_neg_integer()]
  def keyframe_boundaries([_first | rest]), do: [0 | rest]

  @doc "Segment starts for encoded video: every `segment_seconds/0`, from 0 up to the duration."
  @spec grid_boundaries(non_neg_integer()) :: [non_neg_integer()]
  def grid_boundaries(duration_ms),
    do: Enum.to_list(0..(max(duration_ms, 1) - 1)//(@segment_seconds * 1000))

  @doc """
  Which cut segments start a segment of the playlist: the first, then each at least `min_ms`
  after the one before. Indexes into `boundaries`, ascending, from 0.
  """
  @spec group_starts([non_neg_integer()], non_neg_integer()) :: [non_neg_integer()]
  def group_starts(boundaries, min_ms) do
    boundaries
    |> Enum.with_index()
    |> Enum.reduce({[], nil}, fn
      {ms, i}, {starts, last} when last == nil or ms - last >= min_ms -> {[i | starts], ms}
      _cut, acc -> acc
    end)
    |> elem(0)
    |> Enum.reverse()
  end

  @doc """
  Where a run starting at this boundary seeks to. `next_ms` is the next segment's start, nil
  for the last segment.
  """
  @spec seek_ms(non_neg_integer(), non_neg_integer() | nil, boolean()) :: non_neg_integer()
  def seek_ms(0, _next_ms, _copy_video), do: 0
  def seek_ms(boundary_ms, _next_ms, false), do: boundary_ms

  def seek_ms(boundary_ms, next_ms, true) do
    room = next_ms == nil or next_ms - boundary_ms > @copy_seek_past_ms
    boundary_ms + if(room, do: @copy_seek_past_ms, else: @copy_seek_past_close_ms)
  end

  @doc "The HLS muxer's `-hls_time`: every keyframe for copied video, else the grid."
  @spec hls_time(boolean()) :: String.t()
  def hls_time(true), do: "0.1"
  def hls_time(false), do: Integer.to_string(@segment_seconds)

  @doc "Keyframes on the grid. `n_forced` counts from 0 each run, and `t` from 0 after the seek."
  @spec force_key_frames() :: String.t()
  def force_key_frames, do: "expr:gte(t,n_forced*#{@segment_seconds})"

  @doc "Cut segment n's file name, as ffmpeg writes it."
  @spec segment_name(non_neg_integer(), :fmp4 | :ts) :: String.t()
  def segment_name(n, segments), do: "#{n}#{extension(segments)}"

  @doc "`.m4s` for fMP4, `.ts` for MPEG-TS."
  @spec extension(:fmp4 | :ts) :: String.t()
  def extension(:fmp4), do: ".m4s"
  def extension(:ts), do: ".ts"

  @doc "The playlist ffmpeg writes of the segments it cut, next to them."
  def ffmpeg_playlist, do: "ffmpeg.m3u8"

  @doc "fMP4's initialisation segment, next to the media segments."
  def init_segment, do: "init.mp4"
end
