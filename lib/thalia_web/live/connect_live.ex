defmodule ThaliaWeb.ConnectLive do
  @moduledoc """
  Connect a TV or other device: type the code it shows, see which app is
  asking for what, then allow or deny. Seeing who's asking before granting
  anything stops someone being tricked into typing an attacker's code.

  A TV's QR code can link to `/connect?user_code=BCDF-GHJK` to fill it in.
  """
  use ThaliaWeb, :live_view

  alias Thalia.DeviceAuth

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} bare>
      <%= cond do %>
        <% @outcome == :allowed -> %>
          <h1 class="font-display text-2xl">Device connected</h1>
          <p class="mt-2 text-muted">Your device is signing in now. You can close this page.</p>
        <% @outcome == :denied -> %>
          <h1 class="font-display text-2xl">Not allowed</h1>
          <p class="mt-2 text-muted">The device was not signed in. You can close this page.</p>
        <% @asked -> %>
          <h1 class="font-display text-2xl">Allow {@asked.client}?</h1>
          <p class="mt-2 text-muted">
            Code <b class="text-ink">{@asked.user_code}</b>, signed in as <b class="text-ink">{@current_scope.user.username}</b>. Only allow it if this
            is the code on your own screen.
          </p>
          <p class="mt-4">It will be able to:</p>
          <ul class="mt-1 list-disc pl-5 text-sm">
            <li :for={grant <- @asked.grants}>{grant}</li>
          </ul>
          <div class="mt-6 flex gap-2">
            <.button id="allow" variant="primary" phx-click="decide" phx-value-approve="true">
              Allow
            </.button>
            <.button id="deny" variant="ghost" phx-click="decide" phx-value-approve="false">
              Deny
            </.button>
          </div>
        <% true -> %>
          <h1 class="font-display text-2xl">Connect a device</h1>
          <p class="mt-2 mb-6 text-muted">Enter the code shown on your TV.</p>
          <.form for={@form} id="connect-form" phx-submit="lookup">
            <.input
              field={@form[:user_code]}
              label="Code"
              placeholder="BCDF-GHJK"
              autocomplete="off"
              autocapitalize="characters"
              spellcheck="false"
              class="w-full border border-line bg-bg px-3 py-2 font-mono tracking-widest uppercase outline-none focus:border-accent"
              required
            />
            <.button variant="primary" class="w-full" phx-disable-with="Checking…">Continue</.button>
          </.form>
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(params, _session, socket) do
    {:ok,
     socket
     |> assign(page_title: "Connect a device", asked: nil, outcome: nil)
     |> assign(:form, to_form(%{"user_code" => params["user_code"] || ""}, as: :connect))}
  end

  @impl true
  def handle_event("lookup", %{"connect" => %{"user_code" => code}}, socket) do
    case DeviceAuth.lookup(socket.assigns.current_scope, String.trim(code)) do
      {:ok, asked} ->
        {:noreply, assign(socket, :asked, asked)}

      {:error, :not_found} ->
        {:noreply,
         put_flash(socket, :error, "That code isn't waiting to sign in. Check it and try again.")}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("decide", %{"approve" => approve}, socket) do
    approve? = approve == "true"

    case DeviceAuth.decide(socket.assigns.current_scope, socket.assigns.asked.user_code, approve?) do
      :ok -> {:noreply, assign(socket, :outcome, if(approve?, do: :allowed, else: :denied))}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end
end
