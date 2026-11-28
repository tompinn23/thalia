defmodule ThaliaWeb.OAuth.TokenJSON do
  @moduledoc """
  The token endpoints' answers. Keys are snake_case, as the OAuth RFCs name
  them (`TokenResponse`, `DeviceAuthorization` and `OAuthError` in
  priv/openapi.yaml), unlike the camelCase of `/api/v1`.
  """

  def token(%{tokens: tokens}) do
    Map.take(tokens, [:access_token, :token_type, :expires_in, :scope, :refresh_token, :id_token])
  end

  def device(%{device: device}) do
    Map.take(device, [
      :device_code,
      :user_code,
      :verification_uri,
      :verification_uri_complete,
      :expires_in,
      :interval
    ])
  end

  def error(%{error: error, description: description}) do
    %{error: error, error_description: description}
  end
end
