defmodule ThaliaWeb.AdminLive.SettingsForm do
  @moduledoc """
  Saving the `<.settings_form>` component, shared by the Server, Playback and
  Security pages. Each of those does:

      def handle_event("save_settings", %{"settings" => params}, socket) do
        {:noreply, SettingsForm.save(socket, params, @groups)}
      end
  """

  import Phoenix.Component, only: [assign: 3]
  import Phoenix.LiveView, only: [put_flash: 3]

  alias Thalia.Server
  alias ThaliaWeb.MediaHelpers

  @doc "Saves each changed setting, then reloads `@settings` for `groups`."
  def save(socket, params, groups) do
    scope = socket.assigns.current_scope

    errors =
      for setting <- socket.assigns.settings,
          Map.has_key?(params, setting.key),
          value = blank_to_nil(params[setting.key]),
          value != setting.value,
          {:error, reason} <- [Server.save_setting(scope, setting.key, value)] do
        "#{setting.label}: #{MediaHelpers.error_message(reason)}"
      end

    socket
    |> assign(:settings, Server.list_settings(scope, groups))
    |> then(fn socket ->
      if errors == [],
        do: put_flash(socket, :info, "Saved."),
        else: put_flash(socket, :error, Enum.join(errors, " "))
    end)
  end

  defp blank_to_nil(""), do: nil
  defp blank_to_nil(value), do: value
end
