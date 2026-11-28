defmodule ThaliaWeb.ListLive.Index do
  @moduledoc """
  `/collections` and `/playlists`. The same LiveView serves both; the router's
  live action (`:collection` or `:playlist`) says which.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Accounts.Scope
  alias Thalia.Lists

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title={@title}>
        <:actions :if={@can_create?}>
          <.form for={@form} id="new-list-form" phx-submit="create" class="flex items-start gap-2">
            <.input
              field={@form[:name]}
              placeholder={if @kind == :collection, do: "New collection", else: "New playlist"}
              maxlength="200"
              aria-label="Name"
              required
            />
            <.button variant="primary" phx-disable-with="Creating…">Create</.button>
          </.form>
        </:actions>
      </.page_header>

      <p :if={@empty?} id="no-lists" class="px-[clamp(16px,4vw,48px)] text-sm text-muted">
        {if @kind == :collection, do: "No collections yet.", else: "No playlists yet."}
      </p>
      <ul
        id="lists"
        phx-update="stream"
        class="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-4 gap-y-6 px-[clamp(16px,4vw,48px)]"
      >
        <li :for={{dom_id, list} <- @streams.lists} id={dom_id}>
          <.list_card list={list} href={"/#{@kind}s/#{list.id}"} />
        </li>
      </ul>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    kind = socket.assigns.live_action
    scope = socket.assigns.current_scope
    lists = Lists.list_lists(scope, kind)
    title = if kind == :collection, do: "Collections", else: "Playlists"

    {:ok,
     socket
     |> assign(kind: kind, title: title, page_title: title, empty?: lists == [])
     # Anyone can make playlists; collections are curated by admins.
     |> assign(:can_create?, kind == :playlist or Scope.admin?(scope))
     |> assign(:form, to_form(%{"name" => ""}, as: :list))
     |> stream(:lists, lists)}
  end

  @impl true
  def handle_event("create", %{"list" => %{"name" => name}}, socket) do
    %{current_scope: scope, kind: kind} = socket.assigns

    case Lists.create_list(scope, kind, String.trim(name)) do
      {:ok, list} ->
        {:noreply,
         socket
         |> assign(empty?: false, form: to_form(%{"name" => ""}, as: :list))
         |> stream_insert(:lists, list)}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end
end
