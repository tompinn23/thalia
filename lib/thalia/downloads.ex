defmodule Thalia.Downloads do
  @moduledoc """
  Offline copies: the server makes a movie or episode into an MP4, or an audiobook into one
  M4B, in a `Thalia.Downloads.Profile` size, that an app saves and plays without the server
  (`Thalia.Downloads.Encoder` says how). See `Thalia.Downloads.Download`.

  A download asked for is queued (`Thalia.Downloads.Queue`) and made in the background; the
  finished file is kept under `<data_dir>/downloads` until the download is deleted, so an app
  can fetch it again (it resumes with range requests). Asking again for a download the user
  has, of the same item, size and audio track, gives that one back, or retries it if it
  failed.

  Changes are broadcast to the user's topic (`subscribe/1`):

      {:download, %Download{}}       # made, or changed status or progress
      {:download_deleted, id}
  """

  import Ecto.Query

  require Logger

  alias Thalia.Accounts.Scope
  alias Thalia.Downloads.{Download, Profile, Queue}
  alias Thalia.Media
  alias Thalia.Media.Item
  alias Thalia.Repo

  @downloadable [:movie, :episode, :audiobook]
  # Episodes of a show or season asked for at once, at most.
  @max_episodes 500

  @doc "The sizes a download can be made in, largest first."
  @spec list_profiles(Scope.t()) :: [Profile.t()]
  def list_profiles(%Scope{} = _scope), do: Profile.all()

  @doc "The directory downloads are kept in."
  @spec dir() :: String.t()
  def dir, do: Path.join(Application.fetch_env!(:thalia, :data_dir), "downloads")

  @doc """
  The user's downloads, newest first. `item_id:` only those of that item, or of the episodes
  of that show or season.
  """
  @spec list_downloads(Scope.t(), keyword()) :: [Download.t()]
  def list_downloads(%Scope{} = scope, opts \\ []) do
    query =
      from(d in Download,
        where: d.user_id == ^scope.user.id,
        order_by: [desc: d.created_at, desc: d.id]
      )

    query =
      case Keyword.get(opts, :item_id) do
        nil -> query
        item_id -> where(query, [d], d.item_id in subquery(item_and_episodes(item_id)))
      end

    query |> Repo.all() |> label()
  end

  # The item, and the episodes under it when it's a show or season.
  defp item_and_episodes(item_id) do
    from(i in Item,
      left_join: s in Item,
      on: s.id == i.parent_id,
      where: i.id == ^item_id or i.parent_id == ^item_id or s.parent_id == ^item_id,
      select: i.id
    )
  end

  @doc "One of the user's downloads, or nil."
  @spec get_download(Scope.t(), String.t()) :: Download.t() | nil
  def get_download(%Scope{} = scope, id) do
    with {:ok, uuid} <- Ecto.UUID.cast(id),
         %Download{} = download <- Repo.get_by(Download, id: uuid, user_id: scope.user.id) do
      download |> List.wrap() |> label() |> List.first()
    else
      _ -> nil
    end
  end

  @doc """
  Starts making a download of a movie, episode or audiobook in a profile (a
  `Thalia.Downloads.Profile`, or its id as an atom or string).

  Options: `audio_stream:` the audio track (a stream index of the movie's or episode's
  file), else the one the user's preferences pick; `file_id:` which of an item's files, else
  the first.
  """
  @spec request_download(
          Scope.t(),
          integer() | String.t(),
          Profile.t() | atom() | String.t(),
          keyword()
        ) ::
          {:ok, Download.t()}
          | {:error, :not_found | {:invalid, String.t()} | {:unavailable, String.t()}}
  def request_download(%Scope{} = scope, item_id, profile, opts \\ []) do
    with {:ok, profile} <- profile(profile),
         {:ok, id} <- id(item_id),
         %{item: %Item{type: type} = item, files: [_ | _] = files} <-
           Media.get_watch_info(scope, id) || {:error, :not_found},
         true <- type in @downloadable || {:error, :not_found},
         {:ok, file} <- pick_file(item, files, opts[:file_id]) do
      audio = if type == :audiobook, do: nil, else: opts[:audio_stream]
      {:ok, upsert(scope, item, file, profile, audio)}
    else
      %{files: []} -> {:error, {:unavailable, "The item has no files to download"}}
      error -> error
    end
  end

  @doc """
  Starts making downloads of an item: a movie, episode or audiobook as `request_download/4`,
  or every episode of a show or season, in order. `unplayed_only: true` leaves out episodes
  the user has watched. Options as `request_download/4` (but `file_id:` only for one item).
  """
  @spec request_downloads(
          Scope.t(),
          integer() | String.t(),
          Profile.t() | atom() | String.t(),
          keyword()
        ) ::
          {:ok, [Download.t()]}
          | {:error, :not_found | {:invalid, String.t()} | {:unavailable, String.t()}}
  def request_downloads(%Scope{} = scope, item_id, profile, opts \\ []) do
    with {:ok, id} <- id(item_id),
         {:ok, profile} <- profile(profile) do
      case Media.list_episodes(scope, id, limit: @max_episodes) do
        {:ok, %{items: episodes}} ->
          episodes =
            if opts[:unplayed_only],
              do: Enum.reject(episodes, &(&1.watch && &1.watch.played)),
              else: episodes

          opts = Keyword.delete(opts, :file_id)

          downloads =
            for episode <- episodes,
                {:ok, download} <- [request_download(scope, episode.id, profile, opts)],
                do: download

          {:ok, downloads}

        {:error, :no_episodes} ->
          with {:ok, download} <- request_download(scope, id, profile, opts),
               do: {:ok, [download]}

        {:error, :not_found} ->
          {:error, :not_found}
      end
    end
  end

  defp profile(%Profile{} = profile), do: {:ok, profile}

  defp profile(id) do
    case Profile.get(id) do
      nil ->
        names = Enum.map_join(Profile.all(), ", ", &Atom.to_string(&1.id))
        {:error, {:invalid, "profile must be one of #{names}"}}

      profile ->
        {:ok, profile}
    end
  end

  defp id(id) when is_integer(id), do: {:ok, id}

  defp id(id) when is_binary(id) do
    case Integer.parse(id) do
      {n, ""} -> {:ok, n}
      _ -> {:error, :not_found}
    end
  end

  defp id(_id), do: {:error, :not_found}

  # An audiobook's files are its parts: it's recorded by its first.
  defp pick_file(%Item{type: :audiobook}, files, _file_id),
    do: {:ok, hd(Thalia.Audiobooks.order(files))}

  defp pick_file(_item, [file | _], nil), do: {:ok, file}

  defp pick_file(_item, files, file_id) do
    case Enum.find(files, &(&1.id == file_id)) do
      nil -> {:error, {:invalid, "file #{file_id} is not one of the item's files"}}
      file -> {:ok, file}
    end
  end

  # The same download again: itself, or requeued when it failed.
  defp upsert(scope, item, file, profile, audio_stream) do
    existing =
      from(d in Download,
        where:
          d.user_id == ^scope.user.id and d.item_id == ^item.id and d.file_id == ^file.id and
            d.profile == ^profile.id,
        limit: 1
      )
      |> same_audio(audio_stream)
      |> Repo.one()

    download =
      case existing do
        nil ->
          Repo.insert!(%Download{
            user_id: scope.user.id,
            item_id: item.id,
            file_id: file.id,
            profile: profile.id,
            audio_stream: audio_stream
          })

        %Download{status: :failed} = failed ->
          failed
          |> Ecto.Changeset.change(
            status: :queued,
            progress: 0.0,
            error: nil,
            started_at: nil,
            finished_at: nil
          )
          |> Repo.update!()

        download ->
          download
      end

    [download] = label([download])

    if download.status == :queued do
      Queue.enqueue(download.id)
      if existing == nil or existing.status == :failed, do: broadcast(download)
    end

    download
  end

  defp same_audio(query, nil), do: where(query, [d], is_nil(d.audio_stream))
  defp same_audio(query, stream), do: where(query, [d], d.audio_stream == ^stream)

  @doc "Cancels a download being made, or deletes a finished one, and its file."
  @spec delete_download(Scope.t(), String.t()) :: :ok | {:error, :not_found}
  def delete_download(%Scope{} = scope, id) do
    case get_download(scope, id) do
      nil ->
        {:error, :not_found}

      download ->
        Queue.cancel(download.id)
        Repo.delete!(download)
        remove_files(download)

        Phoenix.PubSub.broadcast(
          Thalia.PubSub,
          topic(download.user_id),
          {:download_deleted, download.id}
        )

        :ok
    end
  end

  @doc "A ready download's file: `{:ok, download, path}`; `{:error, :not_ready}` before."
  @spec file(Scope.t(), String.t()) ::
          {:ok, Download.t(), String.t()} | {:error, :not_found | :not_ready}
  def file(%Scope{} = scope, id) do
    case get_download(scope, id) do
      nil ->
        {:error, :not_found}

      %Download{status: :ready, path: path} = download when is_binary(path) ->
        {:ok, download, path}

      %Download{} ->
        {:error, :not_ready}
    end
  end

  @doc "Subscribes the caller to the user's downloads' changes."
  @spec subscribe(Scope.t()) :: :ok | {:error, term()}
  def subscribe(%Scope{} = scope),
    do: Phoenix.PubSub.subscribe(Thalia.PubSub, topic(scope.user.id))

  defp topic(user_id), do: "downloads:#{user_id}"

  ## For the worker

  @doc false
  # Records a change the worker made, and tells the user's subscribers.
  @spec update(Download.t(), keyword()) :: Download.t()
  def update(%Download{} = download, changes) do
    download = download |> Ecto.Changeset.change(changes) |> Repo.update!()
    broadcast(download)
    download
  end

  @doc false
  @spec broadcast(Download.t()) :: :ok
  def broadcast(%Download{} = download) do
    [download] = if download.title == "", do: label([download]), else: [download]

    Phoenix.PubSub.broadcast(Thalia.PubSub, topic(download.user_id), {:download, download})
  end

  @doc false
  # The working directory and the finished file of a download.
  @spec remove_files(Download.t()) :: :ok
  def remove_files(%Download{} = download) do
    File.rm_rf!(work_dir(download.id))
    if download.path, do: File.rm(download.path)
    :ok
  end

  @doc false
  @spec work_dir(String.t()) :: String.t()
  def work_dir(id), do: Path.join(dir(), "#{id}.tmp")

  # Fills in the item's title and type, and the file's URL once ready.
  defp label(downloads) do
    ids = downloads |> Enum.map(& &1.item_id) |> Enum.uniq()
    items = labels(ids)

    Enum.map(downloads, fn d ->
      info = Map.get(items, d.item_id, %{})

      %{
        d
        | type: info[:type],
          title: info[:title] || "",
          show_title: info[:show_title],
          season_number: info[:season_number],
          episode_number: info[:episode_number],
          url: if(d.status == :ready, do: "/api/v1/downloads/#{d.id}/file")
      }
    end)
  end

  defp labels([]), do: %{}

  defp labels(ids) do
    from(i in Item,
      left_join: s in Item,
      on: i.type == :episode and s.id == i.parent_id,
      left_join: sh in Item,
      on: sh.id == s.parent_id,
      where: i.id in ^ids,
      select:
        {i.id,
         %{
           type: i.type,
           title: i.title,
           show_title: sh.title,
           season_number: s.season_number,
           episode_number: i.episode_number
         }}
    )
    |> Repo.all()
    |> Map.new()
  end
end
