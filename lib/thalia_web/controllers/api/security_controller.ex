defmodule ThaliaWeb.API.SecurityController do
  @moduledoc """
  The audit log and signing keys, for admins (`Thalia.Security`):

    * `GET /api/v1/audit` (`listAuditEvents`): newest first, `limit` and `offset`
    * `GET /api/v1/keys` (`listKeys`)
    * `POST /api/v1/keys/rotate` (`rotateKeys`): `{"immediate": true}` for a key that got out
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_admin: 2]

  alias Thalia.Security
  alias ThaliaWeb.API.Params

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_admin

  def audit(conn, params) do
    with {:ok, page} <- Params.page(params) do
      render(conn, :audit, page: Security.list_audit_events(conn.assigns.current_scope, page))
    end
  end

  def keys(conn, _params),
    do: render(conn, :keys, keys: Security.list_keys(conn.assigns.current_scope))

  def rotate(conn, params) do
    with {:ok, immediate} <- immediate(params["immediate"]),
         {:ok, kid} <- Security.rotate_keys(conn.assigns.current_scope, immediate: immediate) do
      json(conn, %{kid: kid})
    end
  end

  defp immediate(value) when is_boolean(value), do: {:ok, value}
  defp immediate(nil), do: {:ok, false}
  defp immediate(_value), do: {:error, {:bad_request, "immediate must be true or false"}}
end
