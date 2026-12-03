defmodule Thalia.ImageResizer.NIF do
  @moduledoc """
  The image NIF (c_src/thalia_image.c), built by the Makefile into `priv/native` next to the
  libvips libraries it links against. Use `Thalia.ImageResizer` and `Thalia.Trickplay`; this is
  libvips' raw view.

  The path is loaded in its native form (backslashes on Windows) so Windows looks for the
  libvips DLLs in the NIF's own directory.
  """
  @on_load :load_nif

  def load_nif do
    :code.priv_dir(:thalia)
    |> :filename.join(~c"native/thalia_image")
    |> :filename.nativename()
    |> :erlang.load_nif(0)
  end

  @doc """
  Scales the JPEG, PNG or WebP image at `source` down to fit within `width` x `height` pixels,
  keeping its aspect ratio and never scaling up, and writes it to `target` in the format its
  extension names. Returns `:ok` or `{:error, message}` with libvips' message. Raises
  `ArgumentError` for a path that isn't a binary, is 4096 bytes or longer, or contains a NUL,
  and for a width or height under 1. Runs on a dirty CPU scheduler, so at most one call per dirty CPU scheduler runs at
  once.
  """
  def thumbnail(_source, _target, _width, _height), do: :erlang.nif_error(:not_loaded)

  @doc """
  Packs the images at `sources` (JPEG, PNG or WebP, all the size of the first) into one of
  `columns` x `rows` of them, row by row, black where there are fewer, and writes it to `target`
  in the format its extension names, at quality 80 and without metadata. Returns `:ok` or
  `{:error, message}`. Raises `ArgumentError` for no sources or more than `columns * rows`, a
  path `thumbnail/3` refuses, and a `columns` or `rows` under 1. Runs on a dirty CPU scheduler.
  """
  def sheet(_sources, _target, _columns, _rows), do: :erlang.nif_error(:not_loaded)
end
