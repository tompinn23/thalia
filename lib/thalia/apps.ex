defmodule Thalia.Apps do
  @moduledoc """
  The OAuth applications that may sign people in (the iOS app, a TV app ...).
  See `Thalia.Apps.Client`.

  Only public clients exist (no secrets). An API request to create one with
  `"type": "confidential"` should get a validation error.

  ## Built-in clients

  calliope's iOS and TV apps are made by `ensure_built_in_clients/0` (run as
  the app starts, `Thalia.Application`) with fixed UUIDs, so they're the same
  on every server. Released builds of those apps send the old readable ids
  ("calliope-ios", "calliope-tv"); `get_client/1` accepts those as aliases,
  so they keep working until the apps are updated to the UUIDs.
  """

  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.Apps.Client
  alias Thalia.Repo
  alias Thalia.Security

  @scopes ~w(openid profile library:read playback library:manage admin)
  @grants [
    {"authorization_code", "Sign-in page (authorization code)"},
    {"refresh_token", "Stay signed in (refresh tokens)"},
    {"urn:ietf:params:oauth:grant-type:device_code", "TV / device code"}
  ]

  @app_scopes ~w(openid profile library:read playback)

  @built_in [
    %{
      client_id: "3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e11",
      alias: "calliope-ios",
      name: "calliope for iOS",
      redirect_uris: ["org.yonside.calliope://oauth/callback"],
      grant_types: ["authorization_code", "refresh_token"],
      scopes: @app_scopes
    },
    %{
      client_id: "8d4c2b1a-7e6f-4a3b-8c2d-5e9f0a1b2c22",
      alias: "calliope-tv",
      name: "calliope for tvOS",
      redirect_uris: [],
      grant_types: ["urn:ietf:params:oauth:grant-type:device_code", "refresh_token"],
      scopes: @app_scopes
    }
  ]

  @aliases Map.new(@built_in, &{&1.alias, &1.client_id})

  def scopes, do: @scopes
  def grants, do: @grants

  @doc "The OAuth names of every grant, for discovery."
  def grant_types, do: Enum.map(@grants, fn {value, _label} -> value end)

  @doc """
  A client by its id (or a built-in client's old readable alias), or nil.
  Anything that isn't a UUID is simply not found.
  """
  @spec get_client(String.t() | nil) :: Client.t() | nil
  def get_client(client_id) when is_binary(client_id) do
    case Ecto.UUID.cast(Map.get(@aliases, client_id, client_id)) do
      {:ok, uuid} -> Repo.get(Client, uuid)
      :error -> nil
    end
  end

  def get_client(_client_id), do: nil

  @spec list_clients(Scope.t()) :: [Client.t()]
  def list_clients(%Scope{} = scope) do
    if Scope.admin?(scope) do
      Repo.all(from c in Client, order_by: [desc: c.built_in, asc: c.name])
    else
      []
    end
  end

  @doc """
  Registers a public client with a newly generated UUID `client_id`.
  `attrs` has `"name"`, `"redirect_uris"`, `"grant_types"` and `"scopes"`.
  """
  @spec create_client(Scope.t(), map()) ::
          {:ok, Client.t()} | {:error, :forbidden | Ecto.Changeset.t()}
  def create_client(%Scope{} = scope, attrs) do
    if Scope.admin?(scope) do
      with {:ok, client} <- %Client{} |> Client.changeset(attrs, @scopes) |> Repo.insert() do
        Security.record("client_created",
          user: scope.user,
          by: scope,
          detail: "#{client.name} (#{client.client_id})"
        )

        {:ok, client}
      end
    else
      {:error, :forbidden}
    end
  end

  @doc "Removes a client, signing out everyone using it. Built-in clients refuse."
  @spec delete_client(Scope.t(), String.t()) ::
          :ok | {:error, :forbidden | :not_found | :built_in}
  def delete_client(%Scope{} = scope, client_id) do
    with true <- Scope.admin?(scope) || {:error, :forbidden},
         %Client{built_in: false} = client <- get_client(client_id) || {:error, :not_found} do
      # The codes and tokens go with it (on_delete: :delete_all).
      Repo.delete!(client)

      Security.record("client_deleted",
        user: scope.user,
        by: scope,
        detail: "#{client.name} (#{client.client_id})"
      )
    else
      %Client{built_in: true} -> {:error, :built_in}
      error -> error
    end
  end

  @doc "Creates (or updates) calliope's built-in clients. Safe to run again."
  def ensure_built_in_clients do
    for app <- @built_in do
      client = Repo.get(Client, app.client_id) || %Client{client_id: app.client_id}

      client
      |> Ecto.Changeset.change(Map.drop(app, [:client_id, :alias]) |> Map.put(:built_in, true))
      |> Repo.insert_or_update!()
    end
  end
end
