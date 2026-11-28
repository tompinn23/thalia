defmodule Thalia.OAuth.JWT do
  @moduledoc """
  RS256 JSON Web Tokens (RFC 7519), signed and checked with jose.

  A JWT is three base64url parts joined by dots: a header (`alg`, `typ`,
  `kid`), the claims, and a signature over the first two.

  `verify/3` checks the header and the signature only. Checking claims
  (`iss`, `aud`, `exp` ...) is the caller's job, because what's right depends
  on the kind of token: see `Thalia.OAuth.verify_access_token/1`.
  """

  @doc "Signs `claims` with the private `JOSE.JWK`, naming the key `kid`."
  @spec sign(map(), String.t(), String.t(), JOSE.JWK.t()) :: String.t()
  def sign(claims, typ, kid, %JOSE.JWK{} = jwk) do
    header = %{"alg" => "RS256", "typ" => typ, "kid" => kid}
    {_, token} = jwk |> JOSE.JWT.sign(header, claims) |> JOSE.JWS.compact()
    token
  end

  @doc """
  Checks the signature with the key `find_key.(kid)` returns (a public
  `JOSE.JWK`, or nil for an unknown kid), that `alg` is RS256 and that `typ`
  is `typ`. Returns the claims.

  `verify_strict` with `["RS256"]` matters: it refuses `"alg": "none"` and
  HMAC tricks, where a forged token tells the verifier how to check it.
  """
  @spec verify(String.t(), String.t(), (String.t() -> JOSE.JWK.t() | nil)) ::
          {:ok, map()} | :error
  def verify(token, typ, find_key) when is_binary(token) do
    # The header is read before the signature is checked, only to find the
    # key; nothing in it is trusted until verify_strict says it's genuine.
    with %JOSE.JWS{fields: %{"kid" => kid}} when is_binary(kid) <- peek(token),
         %JOSE.JWK{} = jwk <- find_key.(kid),
         {true, %JOSE.JWT{fields: claims}, %JOSE.JWS{fields: %{"typ" => ^typ}}} <-
           JOSE.JWT.verify_strict(jwk, ["RS256"], token) do
      {:ok, claims}
    else
      _ -> :error
    end
  end

  def verify(_token, _typ, _find_key), do: :error

  # jose raises on tokens that aren't JWTs at all: not three base64url parts
  # (ArgumentError, CaseClauseError), a header that isn't JSON (ErlangError)
  # or isn't a JSON object (FunctionClauseError). verify_strict returns
  # errors instead of raising, so only the peek needs this.
  defp peek(token) do
    JOSE.JWT.peek_protected(token)
  rescue
    _ in [ArgumentError, CaseClauseError, ErlangError, FunctionClauseError] -> nil
  end
end
