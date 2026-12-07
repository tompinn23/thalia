defmodule ThaliaWeb.API.DownloadController do
  @moduledoc """
  Downloads (`downloads`): offline copies the server makes for an app to save.

    * `GET /api/v1/downloads/profiles` (`listDownloadProfiles`): the sizes
    * `GET /api/v1/downloads` (`listDownloads`): the user's, newest first; `?itemId=` only an
      item's, or a show's or season's episodes'
    * `POST /api/v1/downloads` (`requestDownloads`): `{"itemId", "profile", "audioStream",
      "fileId", "unplayedOnly"}`; 202 with the downloads, one per episode for a show or season
    * `GET /api/v1/downloads/:downloadId` (`getDownload`)
    * `DELETE /api/v1/downloads/:downloadId` (`deleteDownload`): cancels or deletes it
    * `GET /api/v1/downloads/:downloadId/file` (`getDownloadFile`): the finished file, with
      range requests so a cut-off download resumes; also with a media token (`?t=`)

  See `Thalia.Downloads`.
  """
  use ThaliaWeb, :controller

  import Ecto.Changeset
  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.{Downloads, MediaTokens}
  alias Thalia.Downloads.Download
  alias ThaliaWeb.API.{DownloadJSON, Params}
  alias ThaliaWeb.FileResponse

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  def profiles(conn, _params) do
    render(conn, :profiles, profiles: Downloads.list_profiles(conn.assigns.current_scope))
  end

  def index(conn, params) do
    with {:ok, opts} <- index_opts(params) do
      downloads = Downloads.list_downloads(conn.assigns.current_scope, opts)
      render(conn, :index, downloads: downloads, token: token(conn))
    end
  end

  defp index_opts(%{"itemId" => item_id}) do
    case Params.id(item_id) do
      {:ok, id} -> {:ok, item_id: id}
      _ -> {:error, {:bad_request, "itemId must be an item's id"}}
    end
  end

  defp index_opts(_params), do: {:ok, []}

  def create(conn, params) do
    with {:ok, request} <- request(params),
         {:ok, downloads} <-
           Downloads.request_downloads(
             conn.assigns.current_scope,
             request.itemId,
             request.profile,
             audio_stream: request[:audioStream],
             file_id: request[:fileId],
             unplayed_only: request[:unplayedOnly] || false
           ) do
      conn
      |> put_status(:accepted)
      |> render(:index, downloads: downloads, token: token(conn))
    end
  end

  # The spec's DownloadRequest.
  defp request(params) do
    types = %{
      itemId: :integer,
      profile: :string,
      audioStream: :integer,
      fileId: :integer,
      unplayedOnly: :boolean
    }

    {%{}, types}
    |> cast(params, Map.keys(types))
    |> validate_required([:itemId, :profile])
    |> validate_number(:itemId, greater_than: 0)
    |> validate_number(:audioStream, greater_than_or_equal_to: 0)
    |> apply_action(:validate)
    |> case do
      {:ok, request} -> {:ok, request}
      {:error, changeset} -> {:error, {:bad_request, errors(changeset)}}
    end
  end

  defp errors(changeset) do
    changeset
    |> traverse_errors(fn {message, _opts} -> message end)
    |> Enum.map_join("; ", fn {field, messages} -> "#{field} #{Enum.join(messages, ", ")}" end)
  end

  def show(conn, %{"downloadId" => id}) do
    case Downloads.get_download(conn.assigns.current_scope, id) do
      nil -> {:error, :not_found}
      download -> render(conn, :show, download: download, token: token(conn))
    end
  end

  def delete(conn, %{"downloadId" => id}) do
    with :ok <- Downloads.delete_download(conn.assigns.current_scope, id),
         do: send_resp(conn, :no_content, "")
  end

  def file(conn, %{"downloadId" => id}) do
    case Downloads.file(conn.assigns.current_scope, id) do
      {:ok, download, path} ->
        FileResponse.send(
          conn,
          path,
          Download.mime_type(download),
          DownloadJSON.file_name(download),
          :attachment
        )

      {:error, :not_ready} ->
        {:error, {:conflict, "The download isn't ready yet"}}

      error ->
        error
    end
  end

  # Media tokens for the URLs, issued to the user, for an app signed in with a bearer token.
  # The browser has its cookie, and a URL fetched with a media token needs no new one.
  defp token(conn) do
    if bearer?(conn) do
      user_id = conn.assigns.current_scope.user.id
      &MediaTokens.issue({:download, &1}, user_id)
    end
  end

  defp bearer?(conn),
    do: match?(["Bearer " <> _ | _], get_req_header(conn, "authorization"))
end
