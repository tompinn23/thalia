defmodule ThaliaWeb.API.MeJSON do
  @moduledoc "The signed-in account as the API's `Me`, and its `PlaybackPreferences`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Accounts.Scope

  @doc """
  `scopes` are what the token grants; a browser session may do whatever the role allows, so it
  gets the role's. `image_token` is `{token, expires_at}` for every item's artwork, nil without
  `library:read`. Every account may see every library (per-account libraries aren't modelled),
  so `libraries` is null.
  """
  def show(%{scope: %Scope{user: user}, scopes: scopes, image_token: image_token}) do
    {token, expires_at} = image_token || {nil, nil}

    %{
      id: user.id,
      username: user.username,
      role: user.role,
      scopes: scopes,
      imageToken: token,
      imageTokenExpiresAt: datetime(expires_at),
      libraries: nil
    }
  end

  def preferences(%{preferences: prefs}) do
    %{
      audioLanguages: prefs.audio_languages,
      subtitleLanguages: prefs.subtitle_languages,
      subtitleMode: prefs.subtitle_mode
    }
  end
end
