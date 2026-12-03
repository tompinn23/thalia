defmodule ThaliaWeb.API.StreamController do
  @moduledoc """
  Direct play (`streamFile`): `GET` and `HEAD /api/v1/files/:fileId/stream`, a
  media file's bytes exactly as they are on disk, with range requests so
  players can seek. The kernel copies the bytes to the socket (`send_file/5`).

    * `Range` gets 206 with `Content-Range` (see `ThaliaWeb.ByteRange`); a
      range past the end gets 416
    * the ETag and Last-Modified come from the file on disk now (size and
      modified time), not from the last scan, so a replaced file is never
      stitched together from two versions: `If-Range` with an old validator
      gets the whole new file
    * `If-None-Match` / `If-Modified-Since` get 304

  Players send the bearer token, the browser its session cookie, or anything
  handed the playback response's URL its media token (`?t=`, `Thalia.MediaTokens`).
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Media
  alias ThaliaWeb.ByteRange

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  @content_types %{
    ".mkv" => "video/x-matroska",
    ".mk3d" => "video/x-matroska",
    ".webm" => "video/webm",
    ".mp4" => "video/mp4",
    ".m4v" => "video/mp4",
    ".mov" => "video/quicktime",
    ".avi" => "video/x-msvideo",
    ".wmv" => "video/x-ms-wmv",
    ".ts" => "video/mp2t",
    ".m2ts" => "video/mp2t",
    ".mts" => "video/mp2t",
    ".mpg" => "video/mpeg",
    ".mpeg" => "video/mpeg",
    ".flv" => "video/x-flv",
    ".ogv" => "video/ogg",
    ".3gp" => "video/3gpp"
  }

  def show(conn, %{"fileId" => file_id}) do
    with id when is_integer(id) <-
           ThaliaWeb.MediaHelpers.parse_id(file_id) || {:error, :not_found},
         {:ok, path} <- Media.file_path(conn.assigns.current_scope, id),
         {:ok, %{size: size, mtime: mtime}} <- stat(path) do
      etag = ~s("#{Integer.to_string(size, 16)}-#{Integer.to_string(mtime, 16)}")

      conn =
        conn
        |> put_resp_header("accept-ranges", "bytes")
        |> put_resp_header("etag", etag)
        |> put_resp_header("last-modified", http_date(mtime))
        |> put_resp_header("cache-control", "private, no-cache")

      if not_modified?(conn, etag, mtime),
        do: send_resp(conn, 304, ""),
        else: send_range(conn, path, size, range(conn, etag, mtime, size))
    end
  end

  # The file as it is on disk now; 404 when it's gone since the scan, or isn't
  # a plain file. Anything else (it can't be read) is the server's problem.
  defp stat(path) do
    case File.lstat(path, time: :posix) do
      {:ok, %File.Stat{type: :regular} = stat} -> {:ok, stat}
      {:ok, %File.Stat{}} -> {:error, :not_found}
      {:error, reason} when reason in [:enoent, :enotdir] -> {:error, :not_found}
      {:error, reason} -> raise File.Error, reason: reason, action: "read file info", path: path
    end
  end

  defp send_range(conn, _path, size, :unsatisfiable) do
    conn
    |> put_resp_header("content-range", "bytes */#{size}")
    |> put_status(416)
    |> put_view(json: ThaliaWeb.ErrorJSON)
    |> render(:error, status: 416, title: "Range not satisfiable: the file is #{size} bytes")
  end

  defp send_range(conn, path, size, range) do
    {status, offset, length} =
      case range do
        :whole -> {200, 0, size}
        {:partial, first, last} -> {206, first, last - first + 1}
      end

    conn =
      if status == 206,
        do:
          put_resp_header(conn, "content-range", "bytes #{offset}-#{offset + length - 1}/#{size}"),
        else: conn

    conn
    |> put_resp_content_type(content_type(path), nil)
    |> put_resp_header("content-disposition", disposition(path))
    |> send_file(status, path, offset, length)
  end

  # The Range header, honoured only when If-Range (if sent) names this version.
  defp range(conn, etag, mtime, size) do
    if_range = conn |> get_req_header("if-range") |> List.first()

    holds =
      case if_range && String.trim(if_range) do
        nil -> true
        # A strong comparison: a weak tag never matches.
        "\"" <> _tag = tag -> tag == etag
        "W/" <> _tag -> false
        date -> parse_http_date(date) == mtime
      end

    if holds,
      do: ByteRange.parse(conn |> get_req_header("range") |> List.first(), size),
      else: :whole
  end

  # RFC 9110 §13.2.2: If-None-Match wins over If-Modified-Since when both are sent.
  defp not_modified?(conn, etag, mtime) do
    case {get_req_header(conn, "if-none-match"), get_req_header(conn, "if-modified-since")} do
      {[tags | _], _since} ->
        tags
        |> String.split(",")
        |> Enum.map(&(&1 |> String.trim() |> String.trim_leading("W/")))
        |> Enum.any?(&(&1 == "*" or &1 == etag))

      {[], [since | _]} ->
        case parse_http_date(since) do
          nil -> false
          since -> mtime <= since
        end

      {[], []} ->
        false
    end
  end

  defp content_type(path),
    do:
      Map.get(
        @content_types,
        path |> Path.extname() |> String.downcase(),
        "application/octet-stream"
      )

  # inline, so a browser plays it, with the real name for "save as".
  defp disposition(path) do
    name = Path.basename(path)
    ascii = String.replace(name, ~r/[^\x20-\x7e]|["\\]/u, "_")
    ~s(inline; filename="#{ascii}"; filename*=UTF-8''#{URI.encode(name, &URI.char_unreserved?/1)})
  end

  @months ~w(Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec)

  # IMF-fixdate (RFC 9110 §5.6.7), as Last-Modified is written.
  defp http_date(posix),
    do: posix |> DateTime.from_unix!() |> Calendar.strftime("%a, %d %b %Y %H:%M:%S GMT")

  # The IMF-fixdate form only (the obsolete ones are long gone); nil for anything else.
  defp parse_http_date(text) do
    with [_, day, month, year, time] <-
           Regex.run(
             ~r/\A\w{3}, (\d{2}) (\w{3}) (\d{4}) (\d{2}:\d{2}:\d{2}) GMT\z/,
             String.trim(text)
           ),
         index when is_integer(index) <- Enum.find_index(@months, &(&1 == month)),
         {:ok, date} <- Date.new(String.to_integer(year), index + 1, String.to_integer(day)),
         {:ok, time} <- Time.from_iso8601(time),
         {:ok, at} <- DateTime.new(date, time) do
      DateTime.to_unix(at)
    else
      _not_a_date -> nil
    end
  end
end
