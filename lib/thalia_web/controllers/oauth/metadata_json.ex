defmodule ThaliaWeb.OAuth.MetadataJSON do
  def show(%{issuer: iss, scopes: scopes, grant_types: grants}) do
    %{
      issuer: iss,
      authorization_endpoint: iss <> "/oauth/authorize",
      token_endpoint: iss <> "/oauth/token",
      device_authorization_endpoint: iss <> "/oauth/device_authorization",
      revocation_endpoint: iss <> "/oauth/revoke",
      userinfo_endpoint: iss <> "/oauth/userinfo",
      jwks_uri: iss <> "/oauth/jwks",
      end_session_endpoint: iss <> "/oauth/logout",
      scopes_supported: scopes,
      response_types_supported: ["code"],
      response_modes_supported: ["query"],
      grant_types_supported: grants,
      code_challenge_methods_supported: ["S256"],
      token_endpoint_auth_methods_supported: ["none"],
      revocation_endpoint_auth_methods_supported: ["none"],
      subject_types_supported: ["public"],
      id_token_signing_alg_values_supported: ["RS256"],
      claims_supported: [
        "iss",
        "sub",
        "aud",
        "exp",
        "iat",
        "auth_time",
        "nonce",
        "preferred_username",
        "role"
      ],
      prompt_values_supported: ["none", "login"],
      authorization_response_iss_parameter_supported: true
    }
  end
end
