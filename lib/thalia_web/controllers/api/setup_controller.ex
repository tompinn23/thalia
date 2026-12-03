defmodule ThaliaWeb.API.SetupController do
  @moduledoc """
  First-run setup, for anyone (`Thalia.Setup`):

    * `GET /api/v1/setup` (`getSetup`): `{"open": true}` while the first admin can be made
    * `POST /api/v1/setup` (`setup`): `{token, username, password, client?}`, the token being
      the one the server printed to its log. Answers the admin's `User` fields, and with a
      `client` (a `createClient` body) also `client` and `clientSecret` (always null: thalia's
      clients are public). 403 for a wrong token, 409 once set up, 429 after too many wrong ones.
  """
  use ThaliaWeb, :controller

  alias Thalia.Setup
  alias ThaliaWeb.API.{ClientController, ClientJSON, UserJSON}

  action_fallback ThaliaWeb.API.FallbackController

  def show(conn, _params), do: json(conn, %{open: Setup.open?()})

  def create(conn, params) do
    attrs = Map.take(params, ["token", "username", "password"])

    with {:ok, attrs} <- with_client(attrs, params["client"]),
         {:ok, %{admin: admin, client: client}} <- Setup.create_admin(attrs, conn.remote_ip) do
      body =
        if client,
          do:
            Map.merge(UserJSON.user(admin), %{
              client: ClientJSON.client(client),
              clientSecret: nil
            }),
          else: UserJSON.user(admin)

      conn |> put_status(:created) |> json(body)
    end
  end

  defp with_client(attrs, nil), do: {:ok, attrs}

  defp with_client(attrs, %{} = client) do
    with :ok <- ClientController.public(client["type"]),
         do: {:ok, Map.put(attrs, "client", ClientController.client_attrs(client))}
  end

  defp with_client(_attrs, _client), do: {:error, {:bad_request, "client must be an object"}}
end
