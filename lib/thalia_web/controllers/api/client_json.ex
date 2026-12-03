defmodule ThaliaWeb.API.ClientJSON do
  @moduledoc """
  OAuth applications as the API's `OAuthClient`, and a new one as its `CreatedClient`. Every
  client is public (`Thalia.Apps`), so there's never a secret.
  """

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Apps.Client

  def index(%{clients: clients}), do: Enum.map(clients, &client/1)

  def created(%{client: client}), do: %{client: client(client), clientSecret: nil}

  def client(%Client{} = client) do
    %{
      clientId: client.client_id,
      name: client.name,
      type: "public",
      redirectUris: client.redirect_uris,
      scopes: client.scopes,
      grantTypes: client.grant_types,
      builtIn: client.built_in,
      createdAt: datetime(client.created_at)
    }
  end
end
