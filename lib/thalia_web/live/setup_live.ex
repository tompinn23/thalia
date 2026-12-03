defmodule ThaliaWeb.SetupLive do
  @moduledoc """
  First run: creating the first admin with the one-time token the server
  printed to its log. See `Thalia.Setup`.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Setup

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} bare>
      <%= if @open? do %>
        <p class="text-xs font-semibold uppercase tracking-widest text-accent">First run</p>
        <h1 class="mt-1 font-display text-2xl">Welcome to calliope</h1>
        <p class="mt-2 mb-6 text-muted">Create the admin account.</p>
        <.form for={@form} id="setup-form" phx-submit="create">
          <.input
            field={@form[:token]}
            label="Setup token"
            placeholder="From the server's log"
            autocomplete="off"
            spellcheck="false"
            required
          />
          <.input field={@form[:username]} label="Admin username" autocomplete="username" required />
          <.input
            field={@form[:password]}
            type="password"
            label="Password"
            autocomplete="new-password"
            required
          />
          <.button variant="primary" class="w-full" phx-disable-with="Setting up…">
            Create admin
          </.button>
        </.form>
      <% else %>
        <h1 class="font-display text-2xl">All set</h1>
        <p class="mt-2 mb-6 text-muted">calliope has an admin already.</p>
        <.button variant="primary" navigate={~p"/users/log-in"}>Sign in</.button>
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok,
     socket
     |> assign(page_title: "Set up", open?: Setup.open?())
     # The client's address, for the audit log: the socket only has it while mounting.
     |> assign(:ip, get_connect_info(socket, :peer_data)[:address])
     |> assign(:form, to_form(%{}, as: :setup))}
  end

  @impl true
  def handle_event("create", %{"setup" => attrs}, socket) do
    case Setup.create_admin(attrs, socket.assigns.ip) do
      {:ok, _user} ->
        {:noreply,
         socket
         |> put_flash(:info, "Admin created. Sign in to add your first library.")
         |> push_navigate(to: ~p"/users/log-in")}

      {:error, reason} ->
        {:noreply,
         socket
         |> assign(:form, to_form(Map.delete(attrs, "password"), as: :setup))
         |> put_flash(:error, error_message(reason))}
    end
  end
end
