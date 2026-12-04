defmodule ThaliaWeb.OAuth.TokenController do
  @moduledoc """
  The endpoints apps call directly, not through a browser: `/oauth/token`,
  `/oauth/device_authorization` and `/oauth/revoke`. Form-encoded requests,
  JSON answers, never cached (the `:oauth` pipeline).
  """
  use ThaliaWeb, :controller

  alias Thalia.OAuth

  def token(conn, params) do
    case OAuth.token(params, user_agent(conn), conn.remote_ip) do
      {:ok, tokens} -> render(conn, :token, tokens: tokens)
      {:error, error, description} -> error(conn, error, description)
    end
  end

  def device_authorization(conn, params) do
    case OAuth.start_device(params, conn.host) do
      {:ok, device} -> render(conn, :device, device: device)
      {:error, error, description} -> error(conn, error, description)
    end
  end

  # RFC 7009 §2.2: 200 with an empty body, whether or not there was a token.
  def revoke(conn, params) do
    case OAuth.revoke(params) do
      :ok -> send_resp(conn, 200, "")
      {:error, error, description} -> error(conn, error, description)
    end
  end

  # RFC 6749 §5.2: only a client that can't be identified gets a 401.
  defp error(conn, error, description) do
    status = if error == "invalid_client", do: :unauthorized, else: :bad_request

    conn
    |> put_status(status)
    |> render(:error, error: error, description: description)
  end

  defp user_agent(conn), do: conn |> get_req_header("user-agent") |> List.first()
end
