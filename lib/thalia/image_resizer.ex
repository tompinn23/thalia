defmodule Thalia.ImageResizer do
  @moduledoc """
  Scales artwork down to fit a box (a width, a height, or both), keeping its aspect ratio and
  never scaling up, with libvips (`Thalia.ImageResizer.NIF`). Results are kept under
  `<data_dir>/image-cache`, named after the source file's path, size and mtime and the box, so
  one made before the source changed isn't used again. PNGs stay PNG, since logos are transparent; everything else
  comes out as JPEG.

  The NIF runs on a dirty CPU scheduler, so the VM itself bounds how many resizes run at once.
  """

  alias Thalia.ImageResizer.NIF

  @max_width 4096
  # libvips' VIPS_MAX_COORD: no bound on a side the box leaves open.
  @unbounded 10_000_000

  @typedoc "At most this wide and this high; nil leaves that side unbounded, but not both."
  @type box :: {pos_integer(), pos_integer() | nil} | {nil, pos_integer()}

  @doc "The largest width or height that may be asked for."
  def max_width, do: @max_width

  @doc "The image at `source` scaled down to fit `box`, made once and then kept."
  @spec resize(Path.t(), box()) :: {:ok, Path.t()} | {:error, String.t()}
  def resize(source, {width, height} = box)
      when (width in 1..@max_width//1 or (width == nil and height != nil)) and
             (height in 1..@max_width//1 or height == nil) do
    with {:ok, target} <- target(source, box) do
      if File.regular?(target), do: {:ok, target}, else: scale(source, target, box)
    end
  end

  # A raw stat, made from this process: the source may be on a slow network share, and the
  # VM's one file server would hold up every other file operation behind it.
  defp target(source, {width, height}) do
    case :file.read_file_info(source, [:raw, time: :posix]) do
      {:ok, info} ->
        %{size: size, mtime: mtime} = File.Stat.from_record(info)
        extension = if String.downcase(Path.extname(source)) == ".png", do: ".png", else: ".jpg"

        name =
          :crypto.hash(:sha256, "#{source}|#{size}|#{mtime}|#{width}x#{height}")
          |> Base.encode16(case: :lower)

        {:ok,
         Path.join([Application.fetch_env!(:thalia, :data_dir), "image-cache", name <> extension])}

      {:error, reason} ->
        {:error, "#{source} could not be read: #{:file.format_error(reason)}"}
    end
  end

  defp scale(source, target, {width, height}) do
    File.mkdir_p!(Path.dirname(target))
    # Written aside, then renamed: a request racing this one never sees half a file. The
    # extension stays last, since it picks the format libvips writes.
    partial =
      "#{Path.rootname(target)}.#{System.unique_integer([:positive])}.partial#{Path.extname(target)}"

    case NIF.thumbnail(source, partial, width || @unbounded, height || @unbounded) do
      :ok ->
        File.rename!(partial, target)
        {:ok, target}

      {:error, message} ->
        File.rm(partial)

        {:error,
         "libvips could not scale #{source} to fit #{width || "any"}x#{height || "any"}: #{message}"}
    end
  end
end
