defmodule ThaliaWeb.API.MeController do
  @moduledoc """
  The signed-in account:

    * `GET /api/v1/me` (`getMe`)
    * `GET` and `PUT /api/v1/me/preferences` (`getMyPreferences`, `saveMyPreferences`): which
      audio and subtitle tracks to play by default (`Thalia.Preferences`)
    * `GET /api/v1/me/continue` (`continueWatching`, `library:read`): what to watch next
    * `GET /api/v1/me/history` (`watchHistory`, `library:read`): what was played, latest first
    * `GET /api/v1/me/devices` (`listMyDevices`) and `DELETE /api/v1/me/devices/:deviceId`
      (`revokeMyDevice`): where the account is signed in (`Thalia.Users`)
    * `POST /api/v1/me/password` (`changeMyPassword`): needs the current password (403 when
      wrong), and signs out everywhere, this token's refresh included
    * `POST /api/v1/me/sign-out` (`signOutMe`): everywhere, this token's refresh included
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.{Media, MediaTokens, OAuth, Preferences, Users}
  alias ThaliaWeb.API.{ItemJSON, Params, UserJSON}

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "library:read" when action in [:continue, :history]

  def show(conn, _params) do
    scope = conn.assigns.current_scope
    scopes = scope.scopes || OAuth.role_scopes(scope.user)

    image_token =
      if "library:read" in scopes, do: MediaTokens.issue_images(scope.user.id)

    render(conn, :show, scope: scope, scopes: scopes, image_token: image_token)
  end

  def preferences(conn, _params),
    do:
      render(conn, :preferences,
        preferences: Preferences.get_playback(conn.assigns.current_scope)
      )

  # The spec's camelCase PlaybackPreferences; it replaces what was saved.
  def save_preferences(conn, params) do
    attrs = %{
      audio_languages: params["audioLanguages"] || [],
      subtitle_languages: params["subtitleLanguages"] || [],
      subtitle_mode: params["subtitleMode"] || "off"
    }

    with {:ok, preferences} <- Preferences.save_playback(conn.assigns.current_scope, attrs) do
      render(conn, :preferences, preferences: preferences)
    end
  end

  def continue(conn, params) do
    with {:ok, page} <- Params.page(params) do
      conn
      |> put_view(json: ItemJSON)
      |> render(:index, page: Media.continue_watching(conn.assigns.current_scope, page))
    end
  end

  def history(conn, params) do
    with {:ok, page} <- Params.page(params) do
      conn
      |> put_view(json: ItemJSON)
      |> render(:index, page: Media.watch_history(conn.assigns.current_scope, page))
    end
  end

  def devices(conn, _params) do
    conn
    |> put_view(json: UserJSON)
    |> render(:devices, devices: Users.list_devices(conn.assigns.current_scope))
  end

  def revoke_device(conn, %{"deviceId" => device_id}) do
    with :ok <- Users.sign_out_device(conn.assigns.current_scope, device_id) do
      send_resp(conn, :no_content, "")
    end
  end

  def password(conn, %{"newPassword" => new} = params) when is_binary(new) do
    with :ok <-
           Users.change_own_password(conn.assigns.current_scope, params["currentPassword"], new) do
      send_resp(conn, :no_content, "")
    end
  end

  def password(_conn, _params), do: {:error, {:bad_request, "newPassword is required"}}

  def sign_out(conn, _params) do
    with :ok <- Users.sign_out_everywhere(conn.assigns.current_scope) do
      send_resp(conn, :no_content, "")
    end
  end
end
