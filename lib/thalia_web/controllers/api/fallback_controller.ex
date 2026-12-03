defmodule ThaliaWeb.API.FallbackController do
  @moduledoc """
  Turns what API controller actions return on failure into calliope's
  `Error` responses. Controllers say `action_fallback ThaliaWeb.API.FallbackController`
  and can then end in a `with` whose `else` they leave out.
  """
  use Phoenix.Controller, formats: [:json]

  import Plug.Conn

  alias ThaliaWeb.ErrorJSON

  def call(conn, {:error, :not_found}), do: error(conn, :not_found, "Not found")

  def call(conn, {:error, :not_implemented}),
    do: error(conn, :not_implemented, "Not implemented yet")

  # Something the request names can't be had, and why: a file with no video has no trickplay.
  def call(conn, {:error, {:unavailable, message}}),
    do: error(conn, :unprocessable_entity, message)

  # A segment ffmpeg hasn't written yet: players retry.
  def call(conn, {:error, :not_ready}) do
    conn
    |> put_resp_header("retry-after", "1")
    |> error(:service_unavailable, "Not ready yet; try again")
  end

  def call(conn, {:error, :forbidden}),
    do: error(conn, :forbidden, "Not allowed for this account")

  def call(conn, {:error, :wrong_password}),
    do: error(conn, :forbidden, "The current password is wrong")

  def call(conn, {:error, :built_in}),
    do: error(conn, :forbidden, "Built-in apps can't be removed")

  def call(conn, {:error, :last_admin}),
    do: error(conn, :conflict, "There has to be a working admin left")

  def call(conn, {:error, {:already_scanning, library_id, scan_id}}) do
    error(conn, :conflict, "Library #{library_id} is already being scanned (scan #{scan_id})", %{
      scanId: to_string(scan_id)
    })
  end

  def call(conn, {:error, :last_root}),
    do: error(conn, :conflict, "A library keeps at least one folder")

  def call(conn, {:error, :trickplay_disabled}),
    do: error(conn, :conflict, "Trickplay is turned off on this server")

  def call(conn, {:error, :already_set_up}),
    do: error(conn, :conflict, "Setup is done: there is an account already")

  def call(conn, {:error, :wrong_token}),
    do: error(conn, :forbidden, "Wrong setup token; it is in the server's log")

  def call(conn, {:error, :too_many_attempts}),
    do: error(conn, :too_many_requests, "Too many wrong setup tokens; try again later")

  def call(conn, {:error, :locked}),
    do:
      error(
        conn,
        :conflict,
        "The setting is set in the server's config, so it can't be changed here"
      )

  def call(conn, {:error, {:invalid, message}}), do: error(conn, :bad_request, message)

  # Something else already has what the request asks for, e.g. a taken username.
  def call(conn, {:error, {:conflict, message}}), do: error(conn, :conflict, message)

  # A request body that isn't what the spec says, and why.
  def call(conn, {:error, {:bad_request, message}}), do: error(conn, :bad_request, message)

  def call(conn, {:error, :follows_tmdb}),
    do: error(conn, :conflict, "The collection follows TMDB, so it can't be changed by hand")

  def call(conn, {:error, :wrong_item_type}),
    do: error(conn, :bad_request, "That kind of item can't go in this list")

  def call(conn, {:error, :no_episodes}),
    do: error(conn, :bad_request, "Movies and episodes have no episodes")

  def call(conn, {:error, :not_playable}),
    do:
      error(
        conn,
        :bad_request,
        "Shows and seasons aren't played themselves; report their episodes"
      )

  # An HLS session closed while the request waited.
  def call(conn, {:error, :gone}), do: error(conn, :gone, "The session closed")

  def call(conn, {:error, {:failed, message}}), do: error(conn, :internal_server_error, message)

  # Reading the media file failed, in FFmpeg or the probe worker running it.
  def call(conn, {:error, {kind, message}})
      when kind in [:open_failed, :no_stream_info, :read_failed],
      do: error(conn, :internal_server_error, "Reading the file failed (#{kind}): #{message}")

  def call(conn, {:error, reason}) when reason in [:probe_crashed, :probe_timeout],
    do: error(conn, :internal_server_error, "Reading the file failed: #{reason}")

  def call(conn, {:error, %Ecto.Changeset{} = changeset}) do
    error(conn, :bad_request, "Invalid request", details(changeset))
  end

  # nil from a "get" context function: treat as not found.
  def call(conn, nil), do: call(conn, {:error, :not_found})

  defp error(conn, status, title, details \\ %{}) do
    conn
    |> put_status(status)
    |> put_view(json: ErrorJSON)
    |> render(:error, status: Plug.Conn.Status.code(status), title: title, details: details)
  end

  # %{limit: ["must be less than or equal to 500"]}, as the spec's examples show.
  defp details(changeset) do
    Ecto.Changeset.traverse_errors(changeset, fn {message, opts} ->
      Regex.replace(~r"%{(\w+)}", message, fn _, key ->
        opts |> Keyword.get(String.to_existing_atom(key), key) |> to_string()
      end)
    end)
  end
end
