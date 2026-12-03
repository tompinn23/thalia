defmodule Thalia.Segments.Fingerprint do
  @moduledoc """
  Chromaprint fingerprints of where an episode's intro or credits would be: the first part of
  it (up to 10 minutes, less for short episodes) or the last 10 minutes, but never its first
  half. Made by ffmpeg's chromaprint muxer (`Thalia.FFmpeg`) from the first audio stream, and
  kept under `<data_dir>/fingerprints`, named after the file's size and mtime.
  """

  alias Thalia.FFmpeg
  alias Thalia.Media.MediaFile

  @window_ms 600_000
  @min_intro_window_ms 300_000
  @min_duration_ms 120_000
  @timeout_ms :timer.minutes(5)

  @type region :: :intro | :credits
  @typedoc "`items` as `Thalia.Segments.Matcher` takes them; item 0 is at `offset_ms` in the file."
  @type t :: %{items: binary(), offset_ms: non_neg_integer()}

  @doc """
  Whether ffmpeg has the chromaprint muxer. Without it, segments are found from chapter titles
  only. Asked once, then remembered until the server restarts.
  """
  @spec available?() :: boolean()
  def available? do
    case :persistent_term.get({__MODULE__, :available}, nil) do
      nil ->
        available = chromaprint?()
        :persistent_term.put({__MODULE__, :available}, available)
        available

      known ->
        known
    end
  end

  defp chromaprint? do
    case FFmpeg.run(["-hide_banner", "-muxers"], 30_000, false, fn line, found ->
           found or line =~ ~r/\schromaprint\s/
         end) do
      {:ok, found} -> found
      {:error, message} -> raise "could not list ffmpeg's muxers: #{message}"
    end
  end

  @doc """
  The region's fingerprint, made once and then kept. `:none` for a file too short to have one,
  or without audio.
  """
  @spec of(MediaFile.t(), region()) :: {:ok, t()} | :none | {:error, String.t()}
  def of(%MediaFile{duration_ms: duration} = file, region) do
    if is_integer(duration) and duration >= @min_duration_ms and
         Enum.any?(file.streams, &(&1.type == :audio)) do
      {start, length} = window(duration, region)
      path = path(file, region)

      with :ok <- if(File.regular?(path), do: :ok, else: extract(file.path, start, length, path)) do
        {:ok, %{items: File.read!(path), offset_ms: start}}
      end
    else
      :none
    end
  end

  defp window(duration, :intro) do
    half = div(duration, 2)
    {0, min(@window_ms, max(div(duration, 4), min(half, @min_intro_window_ms)))}
  end

  defp window(duration, :credits) do
    start = max(div(duration, 2), duration - @window_ms)
    {start, duration - start}
  end

  # Written aside, then renamed: a fingerprint cut short is never kept.
  defp extract(source, start_ms, length_ms, path) do
    File.mkdir_p!(Path.dirname(path))
    partial = "#{path}.#{System.unique_integer([:positive])}.partial"

    args =
      ["-nostdin", "-hide_banner", "-v", "error", "-ss", seconds(start_ms)] ++
        ["-t", seconds(length_ms), "-i", source, "-map", "0:a:0", "-ac", "1", "-ar", "11025"] ++
        ["-progress", "pipe:1", "-nostats", "-f", "chromaprint", "-fp_format", "raw", partial]

    case FFmpeg.run(args, @timeout_ms, nil, fn _line, nil -> nil end) do
      {:ok, nil} ->
        File.rename!(partial, path)

      {:error, message} ->
        File.rm(partial)
        {:error, "could not fingerprint #{source}: #{message}"}
    end
  end

  defp seconds(ms), do: :erlang.float_to_binary(ms / 1000, decimals: 3)

  defp path(%MediaFile{} = file, region) do
    name = "#{file.id}-#{file.size_bytes}-#{DateTime.to_unix(file.mtime)}-#{region}.fp"
    Path.join([Application.fetch_env!(:thalia, :data_dir), "fingerprints", name])
  end
end
