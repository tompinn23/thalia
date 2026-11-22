defmodule Thalia.Apps do
  @moduledoc """
  The OAuth applications that may sign people in (the iOS app, a TV app ...).

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.
  >
  > Thalia already depends on Boruta (see the `oauth_clients` migration), so
  > this is a good place to wrap `Boruta.Ecto.Admin` once you get to it.

  A client is:

      %{
        client_id: "calliope-ios",
        name: "calliope for iOS",
        type: :public | :confidential,
        redirect_uris: ["calliope://auth"],
        scopes: ["openid", "library:read"],
        grant_types: ["authorization_code", "refresh_token"],
        built_in: false,       # built-in clients can't be removed
        created_at: ~U[...]
      }
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @scopes ~w(openid profile library:read playback library:manage admin)
  @grants [
    {"authorization_code", "Sign-in page (authorization code)"},
    {"refresh_token", "Stay signed in (refresh tokens)"},
    {"urn:ietf:params:oauth:grant-type:device_code", "TV / device code"}
  ]

  def scopes, do: @scopes
  def grants, do: @grants

  @spec list_clients(Scope.t()) :: [map()]
  def list_clients(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  Registers a client. Confidential clients get a secret, shown only once:
  `{:ok, client, secret}`.
  """
  @spec create_client(Scope.t(), map()) :: {:ok, map(), String.t() | nil} | {:error, term()}
  def create_client(%Scope{} = _scope, _attrs), do: Stub.not_implemented()

  @doc "Removes a client, signing out everyone using it."
  @spec delete_client(Scope.t(), String.t()) :: :ok | {:error, term()}
  def delete_client(%Scope{} = _scope, _client_id), do: Stub.not_implemented()
end
