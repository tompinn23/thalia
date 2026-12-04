defmodule Thalia.Metadata.Images do
  @moduledoc """
  Item artwork, from `Thalia.Metadata.ItemMetadata.images`: the absolute path of an image
  file beside the media (see `Thalia.Metadata.Local`), or a provider's URL. A URL's image is
  downloaded the first time it's asked for and kept under `<data_dir>/metadata-images`.
  Provider image URLs are content-addressed (a new image gets a new URL), so a file named
  after its URL never goes stale and needs no table.
  """

  import Ecto.Query

  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Repo

  @extensions %{"image/jpeg" => ".jpg", "image/png" => ".png", "image/webp" => ".webp"}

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
      case stat(source) do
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
      not url?(source) -> {:ok, source}
      path = kept(source) -> {:ok, path}
      true -> download(source)
    end
  end

  defp url?(source), do: String.starts_with?(source, ["http://", "https://"])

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
