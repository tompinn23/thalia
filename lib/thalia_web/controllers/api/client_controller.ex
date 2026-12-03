defmodule ThaliaWeb.API.ClientController do
  @moduledoc """
  The OAuth applications that may sign people in, for admins (`Thalia.Apps`):

    * `GET` and `POST /api/v1/clients` (`listClients`, `createClient`)
    * `DELETE /api/v1/clients/:clientId` (`deleteClient`): built-in apps can't be removed (403)

  Unlike calliope, the server picks a new client's id (a UUID): a `clientId` in the request is
  ignored. Every client is public; `"type": "confidential"` is refused. As in calliope, a
  client asks for every scope when `scopes` is left out, and for the sign-in page and refresh
  tokens when `grantTypes` is.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_admin: 2]

  alias Thalia.Apps

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_admin

  def index(conn, _params),
    do: render(conn, :index, clients: Apps.list_clients(conn.assigns.current_scope))

  def create(conn, params) do
    with :ok <- public(params["type"]),
         {:ok, client} <- Apps.create_client(conn.assigns.current_scope, client_attrs(params)) do
      conn |> put_status(:created) |> render(:created, client: client)
    end
  end

  def delete(conn, %{"clientId" => client_id}) do
    with :ok <- Apps.delete_client(conn.assigns.current_scope, client_id) do
      send_resp(conn, :no_content, "")
    end
  end

  @doc "`:ok` for a public client, the only kind thalia has; a 400 for anything else."
  def public(type) when type in [nil, "public"], do: :ok

  def public(type),
    do: {:error, {:bad_request, "type is #{inspect(type)}: only public clients are supported"}}

  @doc "The spec's camelCase `createClient` body as `Thalia.Apps.create_client/2`'s attrs, with calliope's defaults."
  def client_attrs(params) do
    %{
      "name" => params["name"] || params["clientId"],
      "redirect_uris" => params["redirectUris"] || [],
      "grant_types" => params["grantTypes"] || ["authorization_code", "refresh_token"],
      "scopes" => params["scopes"] || Apps.scopes()
    }
  end
end
