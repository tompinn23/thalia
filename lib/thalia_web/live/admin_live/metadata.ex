defmodule ThaliaWeb.AdminLive.Metadata do
  @moduledoc """
  Metadata (admin): the providers asked about each show, season and movie, in chain order.
  Add a Sonarr, Radarr or fanart.tv, edit, reorder, switch off, remove, and test that one
  answers.

  There are only ever a handful of providers, so this page keeps them in a plain assign
  rather than a stream. Tests run with `start_async/3`, since Req retries a server that's
  down for several seconds before giving up.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Metadata

  @kind_labels %{local: "Local", sonarr: "Sonarr", radarr: "Radarr", fanart: "fanart.tv"}

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="metadata" title="Metadata">
        <:actions>
          <.button :if={!@add_form} id="add-provider" variant="primary" phx-click="show_add">
            Add provider
          </.button>
        </:actions>

        <.meta>
          Asked in this order about every show, season and movie. Earlier providers win; later
          ones only fill in what's still missing.
        </.meta>

        <.admin_card :if={@add_form} id="add-provider-card">
          <h3 class="mb-4 font-semibold">New provider</h3>

          <.form for={@add_form} id="add-provider-form" phx-change="validate_add" phx-submit="create">
            <div class="grid gap-x-4 sm:grid-cols-2">
              <.input
                field={@add_form[:kind]}
                type="select"
                label="Kind"
                options={[{"Sonarr", "sonarr"}, {"Radarr", "radarr"}, {"fanart.tv", "fanart"}]}
              />
              <.input field={@add_form[:name]} label="Name" placeholder="Sonarr" required />
            </div>
            <%= if fanart?(@add_form) do %>
              <.meta class="mb-4 text-xs">
                Logos and other artwork for movies and shows, looked up by the ids found before
                it: put it after Sonarr and Radarr.
              </.meta>
            <% else %>
              <.input
                field={@add_form[:url]}
                label="URL"
                placeholder="http://localhost:8989"
                spellcheck="false"
                required
              />
              <.meta class="-mt-2 mb-4 text-xs">Include any URL base, e.g. /sonarr.</.meta>
            <% end %>
            <.input
              field={@add_form[:api_key]}
              type="password"
              label="API key"
              autocomplete="off"
              required
            />
            <.meta class="-mt-2 mb-4 text-xs">
              {if fanart?(@add_form),
                do: "A personal API key, from your fanart.tv profile.",
                else: "In Settings → General → Security."}
            </.meta>
            <div class="flex gap-2">
              <.button variant="primary" phx-disable-with="Adding…">Add provider</.button>
              <.button type="button" variant="ghost" phx-click="hide_add">Cancel</.button>
            </div>
          </.form>
        </.admin_card>

        <.admin_card
          :for={{provider, index} <- Enum.with_index(@providers)}
          id={"provider-#{provider.id}"}
          muted={!provider.enabled and @editing != provider.id}
        >
          <header class="flex flex-wrap items-start justify-between gap-4">
            <div class="flex items-start gap-4">
              <span class="mt-0.5 font-mono text-sm text-muted">{index + 1}</span>
              <div>
                <h3 class="text-lg font-semibold">
                  {provider.name}
                  <span class="ml-2 align-middle text-xs font-normal uppercase tracking-wide text-muted">
                    {@kind_labels[provider.kind]}
                  </span>
                </h3>
                <p :if={provider.url} class="mt-1 font-mono text-xs text-muted">{provider.url}</p>
                <.meta :if={provider.kind == :local}>
                  The .nfo files next to the media, as Sonarr, Radarr, Kodi and Jellyfin write them.
                </.meta>
                <.meta :if={!provider.enabled}>Switched off.</.meta>
              </div>
            </div>

            <div class="flex items-center gap-1">
              <.button
                id={"move-up-#{provider.id}"}
                variant="ghost"
                size="sm"
                phx-click="move"
                phx-value-id={provider.id}
                phx-value-by="-1"
                disabled={index == 0}
                aria-label="Move up"
              >
                <.icon name="hero-arrow-up" class="size-4" />
              </.button>
              <.button
                id={"move-down-#{provider.id}"}
                variant="ghost"
                size="sm"
                phx-click="move"
                phx-value-id={provider.id}
                phx-value-by="1"
                disabled={index == length(@providers) - 1}
                aria-label="Move down"
              >
                <.icon name="hero-arrow-down" class="size-4" />
              </.button>
            </div>
          </header>

          <div class="mt-4 flex flex-wrap items-center gap-4 text-sm">
            <button
              :if={provider.kind != :local}
              id={"test-#{provider.id}"}
              type="button"
              phx-click="test"
              phx-value-id={provider.id}
              disabled={@tests[provider.id] == :running}
              class="cursor-pointer text-muted transition hover:text-accent disabled:cursor-wait"
            >
              {if @tests[provider.id] == :running, do: "Testing…", else: "Test"}
            </button>
            <button
              :if={provider.kind != :local}
              id={"edit-#{provider.id}"}
              type="button"
              phx-click="edit"
              phx-value-id={provider.id}
              aria-expanded={to_string(@editing == provider.id)}
              class={[
                "cursor-pointer transition hover:text-accent",
                if(@editing == provider.id, do: "text-accent", else: "text-muted")
              ]}
            >
              Edit
            </button>
            <button
              id={"toggle-#{provider.id}"}
              type="button"
              phx-click="toggle"
              phx-value-id={provider.id}
              class="cursor-pointer text-muted transition hover:text-accent"
            >
              {if provider.enabled, do: "Switch off", else: "Switch on"}
            </button>
            <button
              :if={provider.kind != :local}
              id={"remove-#{provider.id}"}
              type="button"
              phx-click="remove"
              phx-value-id={provider.id}
              data-confirm={"Remove #{provider.name}?"}
              class="cursor-pointer text-muted transition hover:text-danger"
            >
              Remove
            </button>

            <span
              :if={@tests[provider.id] == :ok}
              id={"test-ok-#{provider.id}"}
              class="text-emerald-300"
            >
              <.icon name="hero-check" class="size-4 align-[-2px]" /> Connected
            </span>
          </div>

          <p
            :if={match?({:error, _}, @tests[provider.id])}
            id={"test-error-#{provider.id}"}
            class="mt-3 break-words font-mono text-xs text-danger"
          >
            {elem(@tests[provider.id], 1)}
          </p>

          <.form
            :if={@editing == provider.id}
            for={@edit_form}
            id={"edit-provider-#{provider.id}"}
            phx-submit="save"
            class="mt-4 border-t border-line pt-4"
          >
            <input type="hidden" name="provider_id" value={provider.id} />
            <.input field={@edit_form[:name]} label="Name" required />
            <.input
              :if={provider.kind != :fanart}
              field={@edit_form[:url]}
              label="URL"
              spellcheck="false"
              required
            />
            <.input
              name="provider[api_key]"
              id={"api-key-#{provider.id}"}
              value=""
              type="password"
              label="API key"
              placeholder="Unchanged"
              autocomplete="off"
            />
            <div class="flex gap-2">
              <.button variant="primary" phx-disable-with="Saving…">Save</.button>
              <.button type="button" variant="ghost" phx-click="cancel_edit">Cancel</.button>
            </div>
          </.form>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok,
     socket
     |> assign(
       page_title: "Metadata",
       add_form: nil,
       editing: nil,
       edit_form: nil,
       tests: %{},
       kind_labels: @kind_labels
     )
     |> load()}
  end

  defp load(socket) do
    assign(socket, :providers, Metadata.list_providers(socket.assigns.current_scope))
  end

  @impl true
  def handle_event("show_add", _params, socket) do
    {:noreply, assign(socket, :add_form, to_form(Metadata.change_new_provider()))}
  end

  def handle_event("hide_add", _params, socket), do: {:noreply, assign(socket, :add_form, nil)}

  def handle_event("validate_add", %{"provider_config" => params}, socket) do
    form = params |> Metadata.change_new_provider() |> Map.put(:action, :validate) |> to_form()
    {:noreply, assign(socket, :add_form, form)}
  end

  def handle_event("create", %{"provider_config" => params}, socket) do
    case Metadata.create_provider(socket.assigns.current_scope, params) do
      {:ok, provider} ->
        {:noreply,
         socket
         |> assign(:add_form, nil)
         |> put_flash(:info, "#{provider.name} added. Test it to check the URL and key.")
         |> load()}

      {:error, changeset} ->
        {:noreply, assign(socket, :add_form, to_form(changeset))}
    end
  end

  def handle_event("edit", %{"id" => id}, socket) do
    id = String.to_integer(id)

    if socket.assigns.editing == id do
      {:noreply, assign(socket, editing: nil, edit_form: nil)}
    else
      provider = Enum.find(socket.assigns.providers, &(&1.id == id))
      form = provider |> Metadata.change_provider() |> to_form(as: :provider)
      {:noreply, assign(socket, editing: id, edit_form: form)}
    end
  end

  def handle_event("cancel_edit", _params, socket) do
    {:noreply, assign(socket, editing: nil, edit_form: nil)}
  end

  def handle_event("save", %{"provider_id" => id, "provider" => params}, socket) do
    # A blank key field means "keep the saved key", which is never sent to the page.
    params = if params["api_key"] in [nil, ""], do: Map.delete(params, "api_key"), else: params

    case Metadata.update_provider(socket.assigns.current_scope, String.to_integer(id), params) do
      {:ok, provider} ->
        {:noreply,
         socket
         |> assign(editing: nil, edit_form: nil)
         |> update(:tests, &Map.delete(&1, provider.id))
         |> put_flash(:info, "Saved.")
         |> load()}

      {:error, %Ecto.Changeset{} = changeset} ->
        {:noreply, assign(socket, :edit_form, to_form(changeset, as: :provider))}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("toggle", %{"id" => id}, socket) do
    id = String.to_integer(id)
    provider = Enum.find(socket.assigns.providers, &(&1.id == id))

    socket.assigns.current_scope
    |> Metadata.update_provider(id, %{enabled: !provider.enabled})
    |> reply(socket, if(provider.enabled, do: "Switched off.", else: "Switched on."))
  end

  def handle_event("move", %{"id" => id, "by" => by}, socket) do
    ids = Enum.map(socket.assigns.providers, & &1.id)
    from = Enum.find_index(ids, &(&1 == String.to_integer(id)))
    to = from + String.to_integer(by)

    ids =
      if to in 0..(length(ids) - 1)//1,
        do: ids |> List.delete_at(from) |> List.insert_at(to, Enum.at(ids, from)),
        else: ids

    socket.assigns.current_scope
    |> Metadata.reorder_providers(ids)
    |> reply(socket, nil)
  end

  def handle_event("remove", %{"id" => id}, socket) do
    socket.assigns.current_scope
    |> Metadata.delete_provider(String.to_integer(id))
    |> reply(socket, "Removed.")
  end

  def handle_event("test", %{"id" => id}, socket) do
    id = String.to_integer(id)
    provider = Enum.find(socket.assigns.providers, &(&1.id == id))

    {:noreply,
     socket
     |> update(:tests, &Map.put(&1, id, :running))
     |> start_async({:test, id}, fn -> Metadata.test_provider(provider) end)}
  end

  @impl true
  def handle_async({:test, id}, {:ok, result}, socket) do
    {:noreply, update(socket, :tests, &Map.put(&1, id, result))}
  end

  def handle_async({:test, id}, {:exit, reason}, socket) do
    {:noreply, update(socket, :tests, &Map.put(&1, id, {:error, Exception.format_exit(reason)}))}
  end

  defp fanart?(form), do: to_string(form[:kind].value) == "fanart"

  defp reply({:error, reason}, socket, _message),
    do: {:noreply, put_flash(socket, :error, error_message(reason))}

  defp reply(_ok, socket, nil), do: {:noreply, load(socket)}

  defp reply(_ok, socket, message),
    do: {:noreply, socket |> put_flash(:info, message) |> load()}
end
