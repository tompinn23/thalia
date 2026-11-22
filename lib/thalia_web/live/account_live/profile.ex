defmodule ThaliaWeb.AccountLive.Profile do
  @moduledoc "Who you are signed in as, and signing out."
  use ThaliaWeb, :live_view

  alias Thalia.Users

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Account" />
      <.admin_section id="profile" title="Profile">
        <.admin_card>
          <div class="flex items-center gap-4">
            <.avatar name={@current_scope.user.username} class="size-12 text-lg" />
            <div>
              <h3 class="text-lg font-semibold">{@current_scope.user.username}</h3>
              <.meta>
                {if @current_scope.user.role == "admin", do: "Administrator", else: "User"}
              </.meta>
            </div>
          </div>
          <dl class="mt-5 grid grid-cols-[8rem_1fr] gap-y-2 text-sm">
            <dt class="text-muted">Notifications</dt>
            <dd>
              {@current_scope.user.email || "No email"} ·
              <.link navigate={~p"/users/settings"} class="text-accent hover:underline">Change</.link>
            </dd>
          </dl>
          <div class="mt-6 flex flex-wrap gap-2">
            <.button href={~p"/users/log-out"} method="delete" variant="ghost">Sign out</.button>
            <.button
              id="sign-out-everywhere"
              variant="danger"
              phx-click="sign_out_everywhere"
              data-confirm="Sign out on every device?"
            >
              Sign out everywhere
            </.button>
          </div>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket), do: {:ok, assign(socket, :page_title, "Account")}

  @impl true
  def handle_event("sign_out_everywhere", _params, socket) do
    case Users.sign_out_everywhere(socket.assigns.current_scope) do
      :ok -> {:noreply, redirect(socket, to: ~p"/users/log-in")}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end
end
