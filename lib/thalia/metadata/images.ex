defmodule Thalia.Metadata.Images do
  @moduledoc """
  Item artwork, from `Thalia.Metadata.ItemMetadata.images`: the absolute path of an image
  file beside the media (see `Thalia.Metadata.Local`), a provider's URL, or the cover art inside
  an audio file (`attached_picture/2`, see `Thalia.Metadata.Audiobook`). Cover art is taken out
  of its file with ffmpeg the first time it's asked for, and kept like a URL's image, under a
  name that changes when the file does. A URL's image is
  downloaded the first time it's asked for and kept under `<data_dir>/metadata-images`.
  Provider image URLs are content-addressed (a new image gets a new URL), so a file named
  after its URL never goes stale and needs no table.
  """

  import Ecto.Query

  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Repo

  @extensions %{"image/jpeg" => ".jpg", "image/png" => ".png", "image/webp" => ".webp"}
  @attached "attached-pic:"
  @extract_timeout_ms 30_000

  @doc """
  The source for the picture in stream `stream_index` of the media file at `path`: an audio
  file's cover art.
  """
  @spec attached_picture(String.t(), non_neg_integer()) :: String.t()
  def attached_picture(path, stream_index), do: "#{@attached}#{stream_index}:#{path}"

  @doc """
  Where an item's artwork of `kind` ("poster", "backdrop", ...) comes from: a local file's
  path or a provider's URL.
  """
  @spec source(integer(), String.t()) :: {:ok, String.t()} | {:error, :not_found}
  def source(item_id, kind) do
    from(m in ItemMetadata, where: m.item_id == ^item_id, select: m.images)
    |> Repo.one()
    |> case do
      %{^kind => url} -> {:ok, url}
      _ -> {:error, :not_found}
    end
  end

  @doc """
  The headshot URL of the person at `index` (from 0) in an item's people (see
  `Thalia.Metadata.people/1`).
  """
  @spec person_source(integer(), non_neg_integer()) :: {:ok, String.t()} | {:error, :not_found}
  def person_source(item_id, index) do
    case item_id |> Thalia.Metadata.people() |> Enum.at(index) do
      %{image: "http" <> _ = url} -> {:ok, url}
      _ -> {:error, :not_found}
    end
  end

  @doc """
  A tag that changes whenever the source's image does: a URL's own hash, or a local file's
  path, size and mtime hashed. `{:error, :not_found}` for a local file that is gone.
  """
  @spec version(String.t()) :: {:ok, String.t()} | {:error, :not_found}
  def version(source) do
    if url?(source) do
      {:ok, hash(source)}
    else
      case stat(local_path(source)) do
        {:ok, %File.Stat{type: :regular} = stat} ->
          {:ok, hash("#{source}|#{stat.size}|#{stat.mtime}")}

        _missing ->
          {:error, :not_found}
      end
    end
  end

  @doc """
  The image file for a source: a local one as it is, a URL's downloaded first when it isn't
  kept yet. Req retries transient download failures, with warnings.
  """
  @spec file(String.t()) :: {:ok, Path.t()} | {:error, String.t()}
  def file(source) do
    cond do
      attached?(source) -> extracted(source)
      not url?(source) -> {:ok, source}
      path = kept(source) -> {:ok, path}
      true -> download(source)
    end
  end

  defp url?(source), do: String.starts_with?(source, ["http://", "https://"])
  defp attached?(source), do: String.starts_with?(source, @attached)

  # The file a source's image is in, or comes out of.
  defp local_path(@attached <> rest), do: rest |> String.split(":", parts: 2) |> List.last()
  defp local_path(source), do: source

  # The picture out of its media file as a JPEG, kept under its version.
  defp extracted(@attached <> rest = source) do
    [index, path] = String.split(rest, ":", parts: 2)

    with {:ok, version} <- version(source) |> or_message("#{path} is gone") do
      target = base("#{@attached}#{version}") <> ".jpg"

      if File.regular?(target) do
        {:ok, target}
      else
        File.mkdir_p!(Path.dirname(target))
        partial = "#{target}.#{System.unique_integer([:positive])}.partial.jpg"

        args =
          ~w(-nostdin -v error -y -i) ++
            [path] ++
            ~w(-map 0:#{index} -frames:v 1 -c:v mjpeg -q:v 2 -f image2) ++ [partial]

        case Thalia.FFmpeg.run(args, @extract_timeout_ms, nil, fn _line, acc -> acc end) do
          {:ok, _} ->
            File.rename!(partial, target)
            {:ok, target}

          {:error, message} ->
            File.rm(partial)
            {:error, "cover art of #{path}: #{message}"}
        end
      end
    end
  end

  defp or_message({:error, :not_found}, message), do: {:error, message}
  defp or_message(ok, _message), do: ok

  # A raw call, made from this process: the file may be on a slow network share, and the
  # VM's one file server would hold up every other file operation behind it.
  defp stat(path) do
    case :file.read_file_info(path, [:raw, time: :posix]) do
      {:ok, info} -> {:ok, File.Stat.from_record(info)}
      {:error, _} = error -> error
    end
  end

  defp hash(text), do: :crypto.hash(:sha256, text) |> Base.encode16(case: :lower)

  defp kept(url) do
    Enum.find_value(Map.values(@extensions), fn extension ->
      path = base(url) <> extension
      if File.regular?(path), do: path
    end)
  end

  defp download(url) do
    with {:ok, %Req.Response{status: 200} = response} <- Req.get(url, decode_body: false),
         {:ok, extension} <- extension(response) do
      path = base(url) <> extension
      File.mkdir_p!(Path.dirname(path))
      # Written aside, then renamed: a request racing this one never sees half a file.
      partial = "#{path}.#{System.unique_integer([:positive])}.partial"
      File.write!(partial, response.body)
      File.rename!(partial, path)
      {:ok, path}
    else
      {:ok, %Req.Response{status: status, body: body}} ->
        {:error, "GET #{url}: HTTP #{status}: #{String.slice(inspect(body), 0, 200)}"}

      {:error, %{__exception__: true} = exception} ->
        {:error, "GET #{url}: #{Exception.message(exception)}"}

      {:error, reason} when is_binary(reason) ->
        {:error, "GET #{url}: #{reason}"}
    end
  end

  defp extension(response) do
    type = response |> Req.Response.get_header("content-type") |> List.first("") |> media_type()

    case @extensions do
      %{^type => extension} -> {:ok, extension}
      _ -> {:error, "not a JPEG, PNG or WebP image (content-type #{inspect(type)})"}
    end
  end

  defp media_type(content_type) do
    content_type |> String.split(";") |> hd() |> String.trim() |> String.downcase()
  end

  defp base(url) do
    Path.join([Application.fetch_env!(:thalia, :data_dir), "metadata-images", hash(url)])
  end
end
