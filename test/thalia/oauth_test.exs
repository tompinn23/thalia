defmodule Thalia.OAuthTest do
  # Not async: SQLite allows one writer at a time, and this signs keys.
  use Thalia.DataCase

  alias Thalia.OAuth

  describe "check_pkce/2" do
    # RFC 7636 Appendix B.
    @verifier "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
    @challenge "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"

    test "accepts the RFC's example" do
      assert OAuth.check_pkce(@verifier, @challenge) == :ok
    end

    test "refuses a wrong, short or missing verifier" do
      assert {:error, "invalid_grant", _} = OAuth.check_pkce(@verifier <> "x", @challenge)
      assert {:error, "invalid_grant", _} = OAuth.check_pkce("short", @challenge)
      assert {:error, "invalid_request", _} = OAuth.check_pkce(nil, @challenge)
    end
  end

  describe "redirect_uri_matches?/2" do
    test "loopback URIs may use any port" do
      assert OAuth.redirect_uri_matches?(
               "http://127.0.0.1/callback",
               "http://127.0.0.1:51234/callback"
             )

      assert OAuth.redirect_uri_matches?(
               "http://127.0.0.1:8765/callback",
               "http://127.0.0.1:9/callback"
             )

      assert OAuth.redirect_uri_matches?("http://localhost/cb", "http://localhost:3000/cb")
      assert OAuth.redirect_uri_matches?("http://[::1]/cb", "http://[::1]:3000/cb")
    end

    test "but everything else about them must match" do
      refute OAuth.redirect_uri_matches?(
               "http://127.0.0.1/callback",
               "http://localhost:5000/callback"
             )

      refute OAuth.redirect_uri_matches?(
               "http://127.0.0.1/callback",
               "http://127.0.0.1:5000/other"
             )

      refute OAuth.redirect_uri_matches?("http://127.0.0.1/cb", "http://127.0.0.1:5000/cb?x=1")
      refute OAuth.redirect_uri_matches?("http://127.0.0.1/cb", "https://127.0.0.1:5000/cb")
      refute OAuth.redirect_uri_matches?("http://127.0.0.1/cb", "http://evil@127.0.0.1:5000/cb")

      refute OAuth.redirect_uri_matches?(
               "http://127.0.0.1/cb",
               "http://127.0.0.1.evil.example/cb"
             )
    end

    test "other URIs must match exactly, port included" do
      assert OAuth.redirect_uri_matches?("https://app.example/cb", "https://app.example/cb")
      refute OAuth.redirect_uri_matches?("https://app.example/cb", "https://app.example:8443/cb")

      refute OAuth.redirect_uri_matches?(
               "org.yonside.calliope://oauth/callback",
               "org.yonside.calliope://oauth/other"
             )
    end
  end

  describe "normalize_user_code/1" do
    test "tidies what people type" do
      assert OAuth.normalize_user_code("bcdf-ghjk") == "BCDF-GHJK"
      assert OAuth.normalize_user_code(" BCDF GHJK ") == "BCDF-GHJK"
      assert OAuth.normalize_user_code("BCDFGHJK") == "BCDF-GHJK"
    end

    test "rejects what can't be a code" do
      assert OAuth.normalize_user_code("BCDF") == nil
      assert OAuth.normalize_user_code("AEIO-UAEI") == nil
      assert OAuth.normalize_user_code(nil) == nil
    end
  end

  describe "JWT" do
    test "refuses tampered tokens and other kinds of token" do
      {kid, key} = OAuth.Keys.signing_key()
      token = OAuth.JWT.sign(%{"sub" => "1"}, "at+jwt", kid, key)
      find_key = &OAuth.Keys.public_key/1

      assert {:ok, %{"sub" => "1"}} = OAuth.JWT.verify(token, "at+jwt", find_key)
      # An id_token (typ JWT) mustn't pass as an access token, or the reverse.
      assert :error = OAuth.JWT.verify(token, "JWT", find_key)

      [header, _claims, signature] = String.split(token, ".")
      forged = Base.url_encode64(~s({"sub":"2"}), padding: false)
      assert :error = OAuth.JWT.verify("#{header}.#{forged}.#{signature}", "at+jwt", find_key)
      assert :error = OAuth.JWT.verify("not a jwt", "at+jwt", find_key)
    end
  end
end
