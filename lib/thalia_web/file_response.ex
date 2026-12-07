defmodule ThaliaWeb.FileResponse do
  @moduledoc """
  Sends a file on disk the way players and download managers want it, for direct play
  (`ThaliaWeb.API.StreamController`) and downloads (`ThaliaWeb.API.DownloadController`):

    * `Range` gets 206 with `Content-Range` (see `ThaliaWeb.ByteRange`); a
      range past the end gets 416
    * the ETag and Last-Modified come from the file on disk now (size and
      modified time), so a replaced file is never stitched together from two
      versions: `If-Range` with an old validator gets the whole new file
    * `If-None-Match` / `If-Modified-Since` get 304

  The kernel copies the bytes to the socket (`send_file/5`).
  """

  import Plug.Conn
  import Phoenix.Controller, only: [put_view: 2, render: 3]

  alias ThaliaWeb.ByteRange

  @doc """
  Sends the file at `path` as `content_type`, named `name` in its Content-Disposition
  (`:inline` or `:attachment`). `{:error, :not_found}` when it's gone or isn't a plain file.
  """
  @spec send(Plug.Conn.t(), String.t(), String.t(), String.t(), :inline | :attachment) ::
          Plug.Conn.t() | {:error, :not_found}
  def send(conn, path, content_type, name, disposition) do
    with {:ok, %{size: size, mtime: mtime}} <- stat(path) do
      etag = ~s("#{Integer.to_string(size, 16)}-#{Integer.to_string(mtime, 16)}")

      conn =
        conn
        |> put_resp_header("accept-ranges", "bytes")
        |> put_resp_header("etag", etag)
        |> put_resp_header("last-modified", http_date(mtime))
        |> put_resp_header("cache-control", "private, no-cache")

      if not_modified?(conn, etag, mtime),
        do: send_resp(conn, 304, ""),
        else:
          send_range(
            conn,
            path,
            size,
            range(conn, etag, mtime, size),
            content_type,
            name,
            disposition
          )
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

  defp send_range(conn, _path, size, :unsatisfiable, _type, _name, _disposition) do
    conn
    |> put_resp_header("content-range", "bytes */#{size}")
    |> put_status(416)
    |> put_view(json: ThaliaWeb.ErrorJSON)
    |> render(:error, status: 416, title: "Range not satisfiable: the file is #{size} bytes")
  end

  defp send_range(conn, path, size, range, type, name, disposition) do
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
    |> put_resp_content_type(type, nil)
    |> put_resp_header("content-disposition", disposition(disposition, name))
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

  # inline, so a browser plays it, or attachment, to save it; with the name for "save as".
  defp disposition(kind, name) do
    ascii = String.replace(name, ~r/[^\x20-\x7e]|["\\]/u, "_")

    ~s(#{kind}; filename="#{ascii}"; filename*=UTF-8''#{URI.encode(name, &URI.char_unreserved?/1)})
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
