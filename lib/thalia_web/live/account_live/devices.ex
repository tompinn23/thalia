defmodule ThaliaWeb.AccountLive.Devices do
  @moduledoc "Where you're signed in, and signing one of them out."
  use ThaliaWeb, :live_view

  alias Thalia.Users

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Account" />
      <.admin_section id="devices" title="Devices">
        <.empty :if={@empty?} id="no-devices">Nothing else is signed in.</.empty>
        <ul
          id="device-list"
          phx-update="stream"
          class="divide-y divide-line border border-line bg-surface"
        >
          <li
            :for={{dom_id, device} <- @streams.devices}
            id={dom_id}
            class="flex items-center justify-between gap-4 px-5 py-3"
          >
            <div>
              <p class="font-semibold">{device.device || "Unknown device"}</p>
              <.meta>
                {device.client_name} · signed in {ago(device.signed_in_at)} · last used {ago(
                  device.last_used_at
                )}
              </.meta>
            </div>
            <.button variant="ghost" phx-click="sign_out" phx-value-id={device.id}>Sign out</.button>
          </li>
        </ul>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    devices = Users.list_devices(socket.assigns.current_scope)

    {:ok,
     socket
     |> assign(page_title: "Devices", empty?: devices == [])
     |> stream(:devices, devices)}
  end

  @impl true
  def handle_event("sign_out", %{"id" => id}, socket) do
    case Users.sign_out_device(socket.assigns.current_scope, id) do
      :ok -> {:noreply, stream_delete_by_dom_id(socket, :devices, "devices-#{id}")}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end
end
