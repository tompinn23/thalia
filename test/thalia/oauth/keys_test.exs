defmodule Thalia.OAuth.KeysTest do
  use Thalia.DataCase

  alias Thalia.OAuth.Keys

  defp kids(%{keys: keys}), do: keys |> Enum.map(& &1["kid"]) |> Enum.sort()

  test "a rotation publishes the new key first, and the old one verifies until its tokens expire" do
    {old, _jwk} = Keys.signing_key()

    new = Keys.rotate(false)

    # Published ahead, the old key still signing and verifying.
    assert {^old, _} = Keys.signing_key()
    assert kids(Keys.jwks()) == Enum.sort([old, new])
    assert %JOSE.JWK{} = Keys.public_key(old)

    assert [%{kid: ^new, retired_at: nil}, %{kid: ^old, retired_at: retiring}] = Keys.list()
    assert DateTime.compare(retiring, DateTime.utc_now()) == :gt
  end

  test "an immediate rotation signs with the new key at once, and the old ones stop verifying" do
    {old, _jwk} = Keys.signing_key()
    pending = Keys.rotate(false)

    leaked = Keys.rotate(true)

    assert {^leaked, _} = Keys.signing_key()
    assert Keys.public_key(old) == nil
    assert Keys.public_key(pending) == nil
    assert kids(Keys.jwks()) == [leaked]
  end
end
