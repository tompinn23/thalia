defmodule ThaliaWeb.ListLive.Show do
  @moduledoc """
  One collection or playlist: play it, rename it, delete it, and (for lists
  made by hand) remove or reorder what's in it.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Accounts.Scope
  alias Thalia.Lists

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@view} id="no-list" title={"No such #{@kind}"} />
      <%= if @view do %>
        <.page_header title={@view.list.name}>
          <:meta>
            {pluralize(@view.list.item_count, "item")}{if @view.list.source == :tmdb,
              do: " · From TMDB"}
          </:meta>

          <:actions>
            <.button :if={@first} id="play-list" variant="primary" navigate={play_path(@first)}>
              <.icon name="hero-play-solid" class="size-4" /> Play
            </.button>
            <.button :if={@editable?} id="edit-list" variant="ghost" phx-click="edit">Edit</.button>
            <.button
              :if={@editable?}
              id="delete-list"
              variant="danger"
              phx-click="delete"
              data-confirm={"Delete this #{@kind}?"}
            >
              Delete
            </.button>
          </:actions>
        </.page_header>

        <p
          :if={@view.list.overview}
          class="-mt-2 mb-6 max-w-3xl px-[clamp(16px,4vw,48px)] text-ink/80"
        >
          {@view.list.overview}
        </p>

        <.form
          :if={@form}
          for={@form}
          id="edit-list-form"
          phx-submit="save"
          class="mb-8 max-w-xl px-[clamp(16px,4vw,48px)]"
        >
          <.input field={@form[:name]} label="Name" maxlength="200" required />
          <.input field={@form[:overview]} type="textarea" label="Description" rows="3" />
          <div class="flex gap-2">
            <.button variant="primary" phx-disable-with="Saving…">Save</.button>
            <.button type="button" variant="ghost" phx-click="cancel_edit">Cancel</.button>
          </div>
        </.form>

        <p
          :if={@view.items == []}
          id="list-empty"
          class="px-[clamp(16px,4vw,48px)] text-sm text-muted"
        >
          Nothing in it yet.
        </p>

        <ul
          id="list-items"
          phx-update="stream"
          class="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-4 gap-y-6 px-[clamp(16px,4vw,48px)]"
        >
          <li :for={{dom_id, item} <- @streams.items} id={dom_id}>
            <.poster_card item={item} />
            <div :if={@members_editable?} class="mt-2 flex gap-1">
              <.button
                :if={@kind == :playlist}
                variant="ghost"
                size="sm"
                phx-click="move"
                phx-value-id={item.id}
                phx-value-by="-1"
                aria-label={"Move #{item.title} earlier"}
              >
                ←
              </.button>

              <.button
                :if={@kind == :playlist}
                variant="ghost"
                size="sm"
                phx-click="move"
                phx-value-id={item.id}
                phx-value-by="1"
                aria-label={"Move #{item.title} later"}
              >
                →
              </.button>

              <.button
                variant="ghost"
                size="sm"
                phx-click="remove"
                phx-value-id={item.id}
              >
                Remove
              </.button>
            </div>
          </li>
        </ul>
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    {:ok,
     socket |> assign(kind: socket.assigns.live_action, id: parse_id(id), form: nil) |> load()}
  end

  defp load(socket) do
    %{current_scope: scope, kind: kind, id: id} = socket.assigns
    view = id && Lists.get_list(scope, kind, id)
    editable? = view != nil and (kind == :playlist or Scope.admin?(scope))

    socket
    |> assign(:view, view)
    |> assign(:page_title, if(view, do: view.list.name, else: "No such #{kind}"))
    |> assign(:first, view && Enum.find(view.items, &play_path/1))
    |> assign(:editable?, editable?)
    |> assign(:members_editable?, editable? and view.list.source == :manual)
    |> stream(:items, (view && view.items) || [], reset: true)
  end

  @impl true
  def handle_event("edit", _params, socket) do
    list = socket.assigns.view.list
    form = to_form(%{"name" => list.name, "overview" => list.overview || ""}, as: :list)
    {:noreply, assign(socket, :form, form)}
  end

  def handle_event("cancel_edit", _params, socket), do: {:noreply, assign(socket, :form, nil)}

  def handle_event("save", %{"list" => attrs}, socket) do
    socket.assigns
    |> then(&Lists.update_list(&1.current_scope, &1.kind, &1.id, attrs))
    |> reply(socket |> assign(:form, nil))
  end

  def handle_event("delete", _params, socket) do
    %{current_scope: scope, kind: kind, id: id} = socket.assigns

    case Lists.delete_list(scope, kind, id) do
      :ok -> {:noreply, push_navigate(socket, to: "/#{kind}s")}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("remove", %{"id" => item_id}, socket) do
    %{current_scope: scope, kind: kind, id: id} = socket.assigns
    reply(Lists.remove_item(scope, kind, id, String.to_integer(item_id)), socket)
  end

  # The API sets a playlist's order as a whole, so swap the item with its
  # neighbour here and send the full list of ids.
  def handle_event("move", %{"id" => item_id, "by" => by}, socket) do
    %{current_scope: scope, id: id, view: view} = socket.assigns
    ids = Enum.map(view.items, & &1.id)
    from = Enum.find_index(ids, &(&1 == String.to_integer(item_id)))
    to = from && from + String.to_integer(by)

    if from && to in 0..(length(ids) - 1)//1 do
      reordered =
        ids |> List.replace_at(from, Enum.at(ids, to)) |> List.replace_at(to, Enum.at(ids, from))

      reply(Lists.set_items(scope, id, reordered), socket)
    else
      {:noreply, socket}
    end
  end

  # After a change: reload on success, say why on failure.
  defp reply({:error, reason}, socket),
    do: {:noreply, put_flash(socket, :error, error_message(reason))}

  defp reply(_ok, socket), do: {:noreply, load(socket)}
end
