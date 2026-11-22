defmodule Thalia.Apps.Client do
  @moduledoc """
  An OAuth application that may sign people in. Renders as the API's
  `OAuthClient` schema.

  `client_id` is a UUID the server generates when the client is registered.

  `grant_types` keeps the OAuth names: "authorization_code", "refresh_token",
  "urn:ietf:params:oauth:grant-type:device_code". Built-in clients
  (calliope's iOS and TV apps) are made by the server and can't be deleted;
  see `Thalia.Apps.ensure_built_in_clients/0`.

  Every client is public: it has no secret and proves itself with PKCE (or
  the device flow) instead. The spec's `OAuthClient.type` is always rendered
  as "public", and `CreatedClient.client_secret` as null.
  """
  use Ecto.Schema
  import Ecto.Changeset

  @type t :: %__MODULE__{}

  @grant_types ~w(authorization_code refresh_token urn:ietf:params:oauth:grant-type:device_code)

  # The key is client_id, a UUID Ecto generates on insert, not an integer id.
  @primary_key {:client_id, :binary_id, autogenerate: true}
  schema "oauth_clients" do
    field :name, :string
    field :redirect_uris, {:array, :string}, default: []
    field :scopes, {:array, :string}, default: []
    field :grant_types, {:array, :string}, default: []
    # Set in code for the built-in clients, never cast.
    field :built_in, :boolean, default: false

    # The column is inserted_at (like every table); the struct calls it created_at.
    timestamps(type: :utc_datetime, inserted_at: :created_at, inserted_at_source: :inserted_at)
  end

  @doc "For registering a client from the admin page or the API."
  def changeset(client, attrs, allowed_scopes) do
    client
    |> cast(attrs, [:name, :redirect_uris, :scopes, :grant_types])
    |> validate_required([:name])
    |> validate_length(:name, max: 100)
    |> validate_subset(:grant_types, @grant_types)
    |> validate_subset(:scopes, allowed_scopes)
    |> validate_length(:grant_types, min: 1)
    |> validate_change(:redirect_uris, fn :redirect_uris, uris ->
      for uri <- uris, !valid_redirect_uri?(uri), do: {:redirect_uris, "#{uri} isn't allowed"}
    end)
    |> validate_redirect_uris_present()
  end

  # The authorization code flow ends at a redirect, so it needs one.
  defp validate_redirect_uris_present(changeset) do
    grants = get_field(changeset, :grant_types)
    uris = get_field(changeset, :redirect_uris)

    if "authorization_code" in grants and uris == [] do
      add_error(changeset, :redirect_uris, "is needed for the sign-in page grant")
    else
      changeset
    end
  end

  @doc """
  https anywhere, http only to this machine (RFC 8252 §7.3), or an app's own
  scheme like `org.yonside.calliope:` (§7.1). No fragments.
  """
  def valid_redirect_uri?(uri) do
    case URI.new(uri) do
      {:ok, %URI{fragment: nil, scheme: "https", host: host}} when host not in [nil, ""] ->
        true

      {:ok, %URI{fragment: nil, scheme: "http", host: host}} ->
        host in ["localhost", "127.0.0.1", "[::1]", "::1"]

      # A private-use scheme must contain a dot (reverse domain name).
      {:ok, %URI{fragment: nil, scheme: scheme}} when is_binary(scheme) ->
        String.contains?(scheme, ".")

      _ ->
        false
    end
  end
end
