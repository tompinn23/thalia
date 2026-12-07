defmodule ThaliaWeb.AccountLive.Downloads do
  @moduledoc """
  Your downloads: being made, ready to save, or failed. Updated live as they're made
  (`Thalia.Downloads.subscribe/1`).
  """
  use ThaliaWeb, :live_view

  alias Thalia.Downloads

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Account" />
      <.admin_section id="downloads" title="Downloads">
        <.empty :if={@empty?} id="no-downloads">
          Nothing downloaded. Use a movie's, episode's or audiobook's ⋯ menu to make one.
        </.empty>
        <ul
          id="download-list"
          phx-update="stream"
          class="divide-y divide-line border border-line bg-surface"
        >
          <li
            :for={{dom_id, d} <- @streams.downloads}
            id={dom_id}
            class="flex items-center justify-between gap-4 px-5 py-3"
          >
            <div class="min-w-0 flex-1">
              <p class="truncate font-semibold">
                {if d.show_title, do: "#{d.show_title} · #{d.title}", else: d.title}
              </p>
              <.meta>
                {size_label(d)}{if d.size_bytes, do: " · #{file_size(d.size_bytes)}"} · {ago(
                  d.created_at
                )}
              </.meta>
              <div :if={d.status in [:queued, :running]} class="mt-2 flex items-center gap-3">
                <.progress_bar value={if d.status == :running, do: d.progress} class="max-w-xs" />
                <span class="text-xs text-muted">
                  {if d.status == :queued, do: "Waiting", else: "#{floor(d.progress * 100)}%"}
                </span>
              </div>
              <p :if={d.status == :failed} class="text-sm text-danger">{d.error || "Failed"}</p>
            </div>
            <div class="flex gap-2">
              <.button :if={d.status == :ready && d.url} variant="primary" href={d.url} download>
                Save
              </.button>
              <.button variant="ghost" phx-click="delete" phx-value-id={d.id}>
                {if d.status in [:queued, :running], do: "Cancel", else: "Delete"}
              </.button>
            </div>
          </li>
        </ul>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    scope = socket.assigns.current_scope
    if connected?(socket), do: Downloads.subscribe(scope)
    downloads = Downloads.list_downloads(scope)

    {:ok,
     socket
     |> assign(page_title: "Downloads", empty?: downloads == [])
     |> stream(:downloads, downloads)}
  end

  @impl true
  def handle_event("delete", %{"id" => id}, socket) do
    case Downloads.delete_download(socket.assigns.current_scope, id) do
      :ok -> {:noreply, stream_delete_by_dom_id(socket, :downloads, "downloads-#{id}")}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  @impl true
  def handle_info({:download, download}, socket) do
    # A new one goes on top; one already listed is updated where it is.
    {:noreply,
     socket
     |> assign(:empty?, false)
     |> stream_insert(:downloads, download, at: 0)}
  end

  def handle_info({:download_deleted, id}, socket),
    do: {:noreply, stream_delete_by_dom_id(socket, :downloads, "downloads-#{id}")}

  # What size it was made in: "720p", or "64 kbps" for an audiobook.
  defp size_label(d) do
    profile = Thalia.Downloads.Profile.get(d.profile)
    if d.type == :audiobook, do: profile.book_label, else: profile.label
  end
end
