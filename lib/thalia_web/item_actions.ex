defmodule ThaliaWeb.ItemActions do
  @moduledoc """
  The "⋯" menu on movies, shows, seasons and episodes: mark as watched, add
  to a playlist, download.

  LiveViews that show those menus add `on_mount ThaliaWeb.ItemActions`. This
  hook then handles the menu's events itself, through `attach_hook/4`, and
  when something changed it sends the LiveView `:reload` so it can fetch
  fresh data (implement `handle_info(:reload, socket)`).
  """

  import Phoenix.Component, only: [assign: 3]
  import Phoenix.LiveView

  alias Thalia.{Downloads, Lists, Media}
  alias Thalia.Media.Item
  alias ThaliaWeb.MediaHelpers

  def on_mount(:default, _params, _session, socket) do
    scope = socket.assigns.current_scope

    socket =
      socket
      |> assign(:menu_playlists, Lists.list_lists(scope, :playlist))
      |> assign(:menu_profiles, Downloads.list_profiles(scope))
      |> attach_hook(:item_actions, :handle_event, &handle_event/3)

    {:cont, socket}
  end

  @doc """
  The menu for an item, for `<.item_menu actions={...}>`. Pass the socket's
  assigns so it can list the user's playlists and download sizes.
  """
  def menu(assigns, %Item{} = item, noun \\ nil) do
    noun = noun && " " <> noun
    played? = item.watch && item.watch.played

    {done, undone} =
      if item.type == :audiobook, do: {"finished", "unfinished"}, else: {"watched", "unwatched"}

    watched = %{
      label: if(played?, do: "Mark#{noun} as #{undone}", else: "Mark#{noun} as #{done}"),
      event: "set_watched",
      value: %{id: item.id, watched: !played?}
    }

    playlists =
      for list <- assigns.menu_playlists, item.type in [:movie, :episode] do
        %{
          label: "Add to #{list.name}",
          event: "add_to_playlist",
          value: %{id: item.id, list: list.id}
        }
      end

    downloads =
      for profile <- assigns.menu_profiles, item.type in [:movie, :episode, :audiobook] do
        size = if item.type == :audiobook, do: profile.book_label, else: profile.label

        %{
          label: "Download · #{size}",
          event: "download",
          value: %{id: item.id, profile: profile.id}
        }
      end

    [watched | playlists] ++ downloads
  end

  defp handle_event("set_watched", %{"id" => id, "watched" => watched}, socket) do
    result = Media.set_watched(socket.assigns.current_scope, id, watched)

    {done, undone} =
      case result do
        {:ok, %Item{type: :audiobook}} -> {"Marked as finished.", "Marked as unfinished."}
        _ -> {"Marked as watched.", "Marked as unwatched."}
      end

    {:halt, report(socket, result, if(watched, do: done, else: undone))}
  end

  defp handle_event("add_to_playlist", %{"id" => id, "list" => list_id}, socket) do
    result = Lists.add_items(socket.assigns.current_scope, :playlist, list_id, [id])
    {:halt, report(socket, result, "Added to the playlist.")}
  end

  defp handle_event("download", %{"id" => id, "profile" => profile_id}, socket) do
    # The param is a string ("medium"); find the profile it names rather than
    # turning user input into an atom.
    profile = Enum.find(socket.assigns.menu_profiles, &(to_string(&1.id) == profile_id))
    result = Downloads.request_download(socket.assigns.current_scope, id, profile)
    {:halt, report(socket, result, "Making the download. It appears under Account · Downloads.")}
  end

  defp handle_event(_event, _params, socket), do: {:cont, socket}

  # :ok or {:ok, _} means it worked.
  defp report(socket, {:error, reason}, _message) do
    put_flash(socket, :error, MediaHelpers.error_message(reason))
  end

  defp report(socket, _ok, message) do
    send(self(), :reload)
    put_flash(socket, :info, message)
  end
end
