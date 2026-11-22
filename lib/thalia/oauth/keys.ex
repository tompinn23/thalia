defmodule Thalia.OAuth.Keys do
  @moduledoc """
  The RSA keys tokens are signed with (`signing_keys`), stored as JWKs.

  There's always one key signing: the newest active one. The first time a
  token is signed and there is none, one is made. Verifying looks the key up
  by the token's `kid`, so tokens signed by an older key keep working until
  that key is retired. Rotation (`Thalia.Security.rotate_keys/1`) is: insert
  a new key, then retire the old one once its tokens have expired.

  Keys are read from the database on every use. That's simple and fine for
  now; cache them (`:persistent_term`) if it ever shows up in profiles.
  """

  import Ecto.Query

  alias Thalia.OAuth.SigningKey
  alias Thalia.Repo

  @doc "The key to sign with now, as `{kid, private_jwk}`."
  @spec signing_key() :: {String.t(), JOSE.JWK.t()}
  def signing_key do
    now = DateTime.utc_now()

    query =
      from k in SigningKey,
        where: k.use == "access_token" and k.activates_at <= ^now and is_nil(k.retired_at),
        order_by: [desc: k.activates_at],
        limit: 1

    key = Repo.one(query) || create_key!()
    {key.kid, JOSE.JWK.from_binary(key.private_jwk)}
  end

  @doc "The public key for `kid`, unless it's unknown or retired."
  @spec public_key(String.t()) :: JOSE.JWK.t() | nil
  def public_key(kid) when is_binary(kid) do
    case Repo.get(SigningKey, kid) do
      %SigningKey{retired_at: nil} = key ->
        key.private_jwk |> JOSE.JWK.from_binary() |> JOSE.JWK.to_public()

      _ ->
        nil
    end
  end

  @doc "Every key that isn't retired, as a JWK Set (RFC 7517) for `/oauth/jwks`."
  @spec jwks() :: %{keys: [map()]}
  def jwks do
    keys = Repo.all(from k in SigningKey, where: is_nil(k.retired_at), order_by: k.created_at)

    %{
      keys:
        for key <- keys do
          # to_public_map drops the private parts (d, p, q ...), leaving kty, n, e.
          {_, public} = key.private_jwk |> JOSE.JWK.from_binary() |> JOSE.JWK.to_public_map()
          Map.merge(public, %{"kid" => key.kid, "use" => "sig", "alg" => key.alg})
        end
    }
  end

  @doc "Makes a new 2048-bit RSA key that signs from now."
  @spec create_key!() :: SigningKey.t()
  def create_key! do
    {_, json} = {:rsa, 2048} |> JOSE.JWK.generate_key() |> JOSE.JWK.to_binary()

    Repo.insert!(%SigningKey{
      kid: Base.url_encode64(:crypto.strong_rand_bytes(12), padding: false),
      use: "access_token",
      private_jwk: json,
      activates_at: DateTime.utc_now(:second)
    })
  end
end
