defmodule Thalia.OAuth.Keys do
  @moduledoc """
  The RSA keys tokens are signed with (`signing_keys`), stored as JWKs.

  A key is published (at `/oauth/jwks`) from when it's made, signs from `activates_at`, and
  verifies until `retired_at`, which may be ahead: a retiring key verifies the tokens it signed
  until they expire, while a newer one signs. There's always one key signing: the newest
  active one; the first time a token is signed and there is none, one is made.

  `rotate/1`: a new key, published at once and signing `publish_ahead` later, so verifiers
  have fetched it by the time tokens carry its `kid`; the old ones retire once the last token
  they sign has expired. Immediately (for a key that got out), the new key signs at once and
  the old ones stop verifying, so every token they signed stops working: apps refresh theirs
  (refresh tokens aren't signed, so a leaked key doesn't touch them). Retired keys are deleted.

  Keys are read from the database on every use. That's simple and fine for
  now; cache them (`:persistent_term`) if it ever shows up in profiles.
  """

  import Ecto.Query

  alias Thalia.OAuth
  alias Thalia.OAuth.SigningKey
  alias Thalia.Repo

  @publish_ahead_seconds 600

  @doc "The key to sign with now, as `{kid, private_jwk}`."
  @spec signing_key() :: {String.t(), JOSE.JWK.t()}
  def signing_key do
    now = DateTime.utc_now()

    query =
      from k in SigningKey,
        where:
          k.use == "access_token" and k.activates_at <= ^now and
            (is_nil(k.retired_at) or k.retired_at > ^now),
        order_by: [desc: k.activates_at],
        limit: 1

    key = Repo.one(query) || create_key!()
    {key.kid, JOSE.JWK.from_binary(key.private_jwk)}
  end

  @doc "The public key for `kid`, unless it's unknown or retired."
  @spec public_key(String.t()) :: JOSE.JWK.t() | nil
  def public_key(kid) when is_binary(kid) do
    case Repo.get(SigningKey, kid) do
      %SigningKey{} = key ->
        if retired?(key, DateTime.utc_now()),
          do: nil,
          else: key.private_jwk |> JOSE.JWK.from_binary() |> JOSE.JWK.to_public()

      nil ->
        nil
    end
  end

  @doc "Every key that isn't retired, as a JWK Set (RFC 7517) for `/oauth/jwks`."
  @spec jwks() :: %{keys: [map()]}
  def jwks do
    now = DateTime.utc_now()

    keys =
      Repo.all(
        from k in SigningKey,
          where: is_nil(k.retired_at) or k.retired_at > ^now,
          order_by: k.created_at
      )

    %{
      keys:
        for key <- keys do
          # to_public_map drops the private parts (d, p, q ...), leaving kty, n, e.
          {_, public} = key.private_jwk |> JOSE.JWK.from_binary() |> JOSE.JWK.to_public_map()
          Map.merge(public, %{"kid" => key.kid, "use" => "sig", "alg" => key.alg})
        end
    }
  end

  @doc "Every key, newest first: signing, pending and retiring ones (retired ones are deleted)."
  @spec list() :: [SigningKey.t()]
  def list,
    do: Repo.all(from k in SigningKey, order_by: [desc: k.created_at, desc: k.activates_at])

  @doc """
  A new key, and the old ones retired: when the last token they sign has expired, or with
  `immediate` at once. Returns the new key's `kid`.
  """
  @spec rotate(boolean()) :: String.t()
  def rotate(immediate) do
    now = DateTime.utc_now(:second)
    activates_at = if immediate, do: now, else: DateTime.add(now, @publish_ahead_seconds)
    retire_at = if immediate, do: now, else: DateTime.add(activates_at, OAuth.access_token_ttl())

    {:ok, key} =
      Repo.transact(fn ->
        # The old keys sign until the new one does, then verify what they signed until it expires.
        Repo.update_all(
          from(k in SigningKey, where: is_nil(k.retired_at) or k.retired_at > ^retire_at),
          set: [retired_at: retire_at]
        )

        # Keys done verifying before now; those retired just now stay listed until the next.
        Repo.delete_all(from k in SigningKey, where: k.retired_at < ^now)
        {:ok, insert_key!(activates_at)}
      end)

    key.kid
  end

  @doc "Makes a new 2048-bit RSA key that signs from now."
  @spec create_key!() :: SigningKey.t()
  def create_key!, do: insert_key!(DateTime.utc_now(:second))

  defp insert_key!(activates_at) do
    {_, json} = {:rsa, 2048} |> JOSE.JWK.generate_key() |> JOSE.JWK.to_binary()

    Repo.insert!(%SigningKey{
      kid: Base.url_encode64(:crypto.strong_rand_bytes(12), padding: false),
      use: "access_token",
      private_jwk: json,
      activates_at: activates_at
    })
  end

  defp retired?(%SigningKey{retired_at: nil}, _now), do: false
  defp retired?(%SigningKey{retired_at: at}, now), do: DateTime.compare(at, now) != :gt
end
