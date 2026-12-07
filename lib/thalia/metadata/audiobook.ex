defmodule Thalia.Metadata.Audiobook do
  @moduledoc """
  What an audiobook says about itself, for `Thalia.Metadata.Refresh`: there are no providers
  for books, so their metadata comes from their files and the folder they're in.

    * overview - the description, synopsis or comment tag, else `desc.txt` or
      `description.txt` in the book's folder
    * genres - the genre tags, split at `;`, `,` and `/`
    * network - the publisher (shown as the book's publisher)
    * poster - `cover.jpg`, `folder.jpg` ... in the book's folder, or `<file>.jpg` beside a
      single-file book; else the cover art inside the first part that has one, which
      `Thalia.Metadata.Images` takes out of it when it's first asked for
  """

  alias Thalia.Audiobooks
  alias Thalia.Media.MediaFile
  alias Thalia.Metadata.Info

  @image_extensions ~w(.jpg .jpeg .png .webp)
  @cover_names ~w(cover folder poster front book default)
  @description_files ~w(desc.txt description.txt summary.txt)
  @max_description_bytes 65_536

  @doc """
  The book's metadata from its `files` (its parts, in any order) and its own folder: nil when
  its folder holds other books too.
  """
  @spec info([MediaFile.t()], String.t() | nil) :: Info.t()
  def info(files, dir) do
    files = Audiobooks.order(files)
    first = List.first(files) || %{tags: %{}}

    %Info{
      overview:
        Audiobooks.tag(first, ~w(description synopsis long_description comment)) ||
          description_file(dir),
      genres: genres(Audiobooks.tag(first, ~w(genre))),
      network: Audiobooks.tag(first, ~w(publisher label)),
      images: cover(files, dir)
    }
  end

  defp genres(nil), do: []

  defp genres(text) do
    text
    |> String.split(~r/[;,\/]/)
    |> Enum.map(&String.trim/1)
    |> Enum.reject(&(&1 == ""))
    |> Enum.uniq()
  end

  defp description_file(nil), do: nil

  defp description_file(dir) do
    Enum.find_value(@description_files, fn name ->
      with {:ok, %File.Stat{size: size}} when size <= @max_description_bytes <-
             File.stat(Path.join(dir, name)),
           {:ok, text} <- File.read(Path.join(dir, name)),
           true <- String.valid?(text),
           text when text != "" <- String.trim(text) do
        text
      else
        _ -> nil
      end
    end)
  end

  defp cover(files, dir) do
    poster =
      folder_cover(dir) || beside_file(files) ||
        Enum.find_value(files, &embedded/1)

    if poster, do: %{"poster" => poster}, else: %{}
  end

  # The first of @cover_names in the folder, ignoring case, by extension preference.
  defp folder_cover(nil), do: nil

  defp folder_cover(dir) do
    images = images(dir)

    Enum.find_value(@cover_names, fn name ->
      Enum.find_value(@image_extensions, &Map.get(images, name <> &1))
    end)
  end

  # A single-file book's "<file>.jpg" or "<file>-cover.jpg".
  defp beside_file([%{path: path}]) do
    base = path |> Path.basename() |> Path.rootname() |> String.downcase()
    images = images(Path.dirname(path))

    Enum.find_value([base, base <> "-cover", base <> "-poster"], fn name ->
      Enum.find_value(@image_extensions, &Map.get(images, name <> &1))
    end)
  end

  defp beside_file(_files), do: nil

  defp embedded(%MediaFile{streams: streams, path: path}) do
    case Enum.find(streams, &(&1.type == :video and &1.attached_pic)) do
      nil -> nil
      stream -> Thalia.Metadata.Images.attached_picture(path, stream.stream_index)
    end
  end

  defp embedded(_file), do: nil

  # Image files in a folder by lower-case name.
  defp images(dir) do
    case File.ls(dir) do
      {:ok, names} ->
        for name <- names,
            String.downcase(Path.extname(name)) in @image_extensions,
            into: %{},
            do: {String.downcase(name), Path.join(dir, name)}

      {:error, _} ->
        %{}
    end
  end
end
