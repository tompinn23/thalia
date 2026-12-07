defmodule ThaliaWeb.AdminLive.Libraries do
  @moduledoc """
  Libraries (admin): scan them, refresh their metadata, see how scans went, manage
  folders, timed scans and naming templates, rename and delete them, and add new ones.

  Each card can open one panel at a time (`@panels`, library id => panel).
  There are only ever a handful of libraries and each has its own UI state,
  so this page keeps them in a plain assign rather than a stream.

  Scan progress arrives as `{:scan, scan}` messages from
  `Thalia.Libraries.subscribe_scans/0`, metadata refreshes as `{:metadata_refresh, ...}`
  from `Thalia.Metadata.Refresher.subscribe/0`.
  """
  use ThaliaWeb, :live_view

  alias Thalia.{Libraries, Metadata}

  @naming_fields [
    {:show_folder, "Show folder", "{Series TitleYear} {imdb-{ImdbId}}", :shows},
    {:season_folder, "Season folder", "Season {season:00}", :shows},
    {:episode, "Episode file",
     "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle}", :shows},
    {:movie_folder, "Movie folder", "{Movie CleanTitle} ({Release Year})", :movies},
    {:movie_file, "Movie file", "{Movie CleanTitle} ({Release Year}) [{Quality Full}]", :movies}
  ]

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="libraries" title="Libraries">
        <:actions>
          <.button :if={!@add_form} id="add-library" variant="primary" phx-click="show_add">
            Add library
          </.button>
        </:actions>

        <.admin_card :if={@add_form} id="add-library-card">
          <h3 class="mb-4 font-semibold">New library</h3>

          <.form for={@add_form} id="add-library-form" phx-change="change_add" phx-submit="create">
            <div class="grid gap-x-4 sm:grid-cols-2">
              <.input field={@add_form[:name]} label="Name" placeholder="TV" required />
              <.input
                field={@add_form[:type]}
                type="select"
                label="Type"
                options={[{"TV shows", "shows"}, {"Movies", "movies"}, {"Audiobooks", "audiobooks"}]}
              />
            </div>

            <.input
              field={@add_form[:roots]}
              label="Folders"
              placeholder="/mnt/media/TV, /mnt/disk2/TV"
              spellcheck="false"
              required
            />
            <.meta class="-mt-2 mb-4 text-xs">Comma separated paths on the server.</.meta>

            <.input
              field={@add_form[:scan_interval_minutes]}
              type="select"
              label="Scan"
              options={scan_interval_options()}
            />
            <.input
              :if={@add_form[:type].value != "audiobooks"}
              field={@add_form[:auto_trickplay]}
              type="checkbox"
              label="Trickplay for new titles"
            /> <.input field={@add_form[:scan_now]} type="checkbox" label="Scan it straight away" />
            <.input
              :if={@add_form[:type].value != "audiobooks"}
              field={@add_form[:with_naming]}
              type="checkbox"
              label="Custom naming templates"
            />
            <.meta :if={@add_form[:type].value == "audiobooks"} class="mb-4 text-xs">
              Books are read from their tags and from Author/Series/Book folders.
            </.meta>
            <.naming_inputs
              :if={
                @add_form[:with_naming].value in [true, "true"] and
                  @add_form[:type].value != "audiobooks"
              }
              form={@add_form}
              type={@add_form[:type].value}
              fields={@naming_fields}
            />
            <div class="flex gap-2">
              <.button variant="primary" phx-disable-with="Adding…">Add library</.button>
              <.button type="button" variant="ghost" phx-click="hide_add">Cancel</.button>
            </div>
          </.form>
        </.admin_card>

        <script :type={Phoenix.LiveView.ColocatedHook} name=".RenameOnDoubleClick">
          export default {
            mounted() {
              this.el.addEventListener("dblclick", () =>
                this.pushEvent("start_rename", {id: Number(this.el.dataset.libraryId)})
              )
            }
          }
        </script>

        <script :type={Phoenix.LiveView.ColocatedHook} name=".SelectOnMount">
          export default {
            mounted() {
              this.el.focus()
              this.el.select()
            }
          }
        </script>

        <.empty :if={@libraries == []} id="no-libraries">
          No libraries yet. Add one, pointing at a folder of shows or movies.
        </.empty>

        <.admin_card
          :for={entry <- @libraries}
          :key={entry.library.id}
          id={"library-#{entry.library.id}"}
        >
          <% library = entry.library %> <% latest = List.first(entry.scans) %>
          <header class="flex flex-wrap items-start justify-between gap-4">
            <div>
              <.form
                :if={@renaming == library.id}
                for={to_form(%{"name" => library.name}, as: :library)}
                id={"rename-#{library.id}"}
                phx-submit="rename"
              >
                <input type="hidden" name="library_id" value={library.id} />
                <input
                  type="text"
                  name="library[name]"
                  id={"name-#{library.id}"}
                  value={library.name}
                  aria-label="Library name"
                  required
                  phx-hook=".SelectOnMount"
                  phx-keydown="cancel_rename"
                  phx-key="Escape"
                  phx-blur="cancel_rename"
                  class="w-full border border-accent bg-bg px-2 py-0.5 text-lg font-semibold outline-none"
                />
              </.form>

              <h3
                :if={@renaming != library.id}
                id={"library-name-#{library.id}"}
                phx-hook=".RenameOnDoubleClick"
                data-library-id={library.id}
                title="Double-click to rename"
                class="cursor-text text-lg font-semibold"
              >
                {library.name}
              </h3>

              <.meta>{summary(entry)}</.meta>

              <p :for={root <- library.roots} class="mt-1 font-mono text-xs text-muted">
                {display_path(root.path)}
              </p>
            </div>

            <div class="flex flex-wrap gap-2">
              <.button
                id={"refresh-metadata-#{library.id}"}
                variant="ghost"
                phx-click="refresh_metadata"
                phx-value-id={library.id}
                disabled={MapSet.member?(@refreshing, library.id)}
              >
                {if MapSet.member?(@refreshing, library.id),
                  do: "Refreshing…",
                  else: "Refresh metadata"}
              </.button>

              <.button
                variant="ghost"
                phx-click="scan"
                phx-value-id={library.id}
                disabled={latest && latest.status in [:queued, :running]}
              >
                {if latest && latest.status in [:queued, :running], do: "Scanning…", else: "Scan now"}
              </.button>

              <.button
                id={"delete-library-#{library.id}"}
                variant="danger"
                phx-click="delete"
                phx-value-id={library.id}
                data-confirm={"Delete #{library.name}? Its titles, scans, metadata, and everyone's progress on them go. The files on disk are left alone."}
              >
                Delete
              </.button>
            </div>
          </header>

          <div class="mt-4">
            <.meta :if={!latest}>Never scanned.</.meta>

            <div :if={latest} class="flex flex-wrap items-center gap-3 text-sm">
              <.status_pill status={latest.status} title={latest.error} />
              <span class="text-muted">
                {ago(latest.finished_at || latest.started_at || latest.queued_at)} · {latest.files_found} found, {latest.files_added} added, {latest.files_updated} updated, {latest.files_removed} removed
                <span :if={latest.files_failed > 0} class="text-danger">
                  , {latest.files_failed} failed
                </span>

                <span :if={latest.keyframes_total > 0} id={"keyframes-#{library.id}"}>
                  · keyframes read {latest.keyframes_done}/{latest.keyframes_total}
                </span>
              </span>
            </div>
          </div>

          <div class="mt-4 flex flex-wrap gap-4 text-sm">
            <button
              :for={{panel, label} <- panels(library)}
              type="button"
              phx-click="toggle_panel"
              phx-value-id={library.id}
              phx-value-panel={panel}
              aria-expanded={to_string(@panels[library.id] == panel)}
              class={[
                "cursor-pointer transition hover:text-accent",
                if(@panels[library.id] == panel, do: "text-accent", else: "text-muted")
              ]}
            >
              {label}
            </button>

            <button
              :if={library.type != :audiobooks}
              type="button"
              phx-click="queue_trickplay"
              phx-value-id={library.id}
              class="cursor-pointer text-muted transition hover:text-accent"
            >
              Queue trickplay
            </button>
          </div>

          <div :if={@panels[library.id]} class="mt-4 border-t border-line pt-4">
            <%= case @panels[library.id] do %>
              <% :folders -> %>
                <ul class="mb-4 divide-y divide-line border border-line">
                  <li
                    :for={root <- library.roots}
                    class="flex items-center justify-between gap-3 px-3 py-2"
                  >
                    <code class="text-sm">{display_path(root.path)}</code>
                    <.button
                      variant="ghost"
                      size="sm"
                      phx-click="remove_root"
                      phx-value-id={library.id}
                      phx-value-root={root.id}
                      disabled={length(library.roots) <= 1}
                      title={if length(library.roots) <= 1, do: "A library keeps at least one folder"}
                      data-confirm="Remove this folder? Its files leave the library."
                    >
                      Remove
                    </.button>
                  </li>
                </ul>

                <.form
                  for={%{}}
                  as={:root}
                  id={"add-root-#{library.id}"}
                  phx-submit="add_root"
                  class="flex items-start gap-2"
                >
                  <input type="hidden" name="library_id" value={library.id} />
                  <.input
                    name="root[path]"
                    value=""
                    placeholder="/mnt/disk2/TV"
                    spellcheck="false"
                    required
                  /> <.button variant="ghost">Add folder</.button>
                </.form>
              <% :automation -> %>
                <.form
                  for={%{}}
                  as={:automation}
                  id={"automation-#{library.id}"}
                  phx-submit="save_automation"
                >
                  <input type="hidden" name="library_id" value={library.id} />
                  <.input
                    type="select"
                    name="automation[scan_interval_minutes]"
                    id={"interval-#{library.id}"}
                    label="Scan"
                    options={scan_interval_options()}
                    value={library.scan_interval_minutes && to_string(library.scan_interval_minutes)}
                  />
                  <.input
                    type="checkbox"
                    name="automation[auto_trickplay]"
                    id={"trickplay-#{library.id}"}
                    label="Trickplay for new titles"
                    value={library.auto_trickplay}
                  /> <.button variant="primary" phx-disable-with="Saving…">Save</.button>
                </.form>
              <% :naming -> %>
                <.meta class="mb-4">
                  Sonarr/Radarr token syntax, tried before the built-in patterns. Leave a field
                  blank to use only the built-in ones. Takes effect on the next scan.
                </.meta>

                <.form
                  for={
                    to_form(Map.new(library.naming || %{}, fn {k, v} -> {to_string(k), v} end),
                      as: :naming
                    )
                  }
                  id={"naming-#{library.id}"}
                  phx-submit="save_naming"
                >
                  <input type="hidden" name="library_id" value={library.id} />
                  <.naming_inputs
                    form={
                      to_form(Map.new(library.naming || %{}, fn {k, v} -> {to_string(k), v} end),
                        as: :naming
                      )
                    }
                    type={library.type}
                    fields={@naming_fields}
                  /> <.button variant="primary" phx-disable-with="Saving…">Save templates</.button>
                </.form>
              <% :history -> %>
                <.meta :if={entry.scans == []}>No scans yet.</.meta>

                <.table :if={entry.scans != []} id={"scans-#{library.id}"} rows={entry.scans}>
                  <:col :let={scan} label="Queued">{ago(scan.queued_at)}</:col>

                  <:col :let={scan} label="Status">
                    <.status_pill status={scan.status} title={scan.error} />
                  </:col>

                  <:col :let={scan} label="Found">{scan.files_found}</:col>

                  <:col :let={scan} label="Added">{scan.files_added}</:col>

                  <:col :let={scan} label="Updated">{scan.files_updated}</:col>

                  <:col :let={scan} label="Removed">{scan.files_removed}</:col>

                  <:col :let={scan} label="Failed">{scan.files_failed}</:col>
                </.table>
            <% end %>
          </div>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  attr :form, :any, required: true
  attr :type, :any, required: true
  attr :fields, :list, required: true

  defp naming_inputs(assigns) do
    ~H"""
    <.input
      :for={{key, label, placeholder, for_type} <- @fields}
      :if={to_string(for_type) == to_string(@type)}
      field={@form[key]}
      label={label}
      placeholder={placeholder}
      spellcheck="false"
      class="w-full border border-line bg-bg px-3 py-2 font-mono text-sm outline-none focus:border-accent"
    />
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    if connected?(socket) do
      Libraries.subscribe_scans()
      Metadata.Refresher.subscribe()
    end

    refreshing = MapSet.new(Metadata.refreshing_libraries(socket.assigns.current_scope))

    {:ok,
     socket
     |> assign(page_title: "Libraries", add_form: nil, panels: %{}, naming_fields: @naming_fields)
     |> assign(:renaming, nil)
     |> assign(:refreshing, refreshing)
     |> load()}
  end

  defp load(socket) do
    assign(socket, :libraries, Libraries.list_admin_libraries(socket.assigns.current_scope))
  end

  # A scan changed: put it at the top of its library's history.
  @impl true
  def handle_info({:scan, scan}, socket) do
    libraries =
      Enum.map(socket.assigns.libraries, fn
        %{library: %{id: id}} = entry when id == scan.library_id ->
          %{entry | scans: [scan | Enum.reject(entry.scans, &(&1.id == scan.id))]}

        entry ->
          entry
      end)

    {:noreply, assign(socket, :libraries, libraries)}
  end

  def handle_info({:metadata_refresh, library_id, :running}, socket) do
    {:noreply, update(socket, :refreshing, &MapSet.put(&1, library_id))}
  end

  def handle_info({:metadata_refresh, library_id, {:done, result}}, socket) do
    counts =
      case library_type(socket, library_id) do
        :shows -> "#{result.shows} shows, #{result.seasons} seasons, #{result.episodes} episodes"
        :audiobooks -> "#{result.audiobooks} audiobooks"
        _movies -> "#{result.movies} movies"
      end

    failures =
      case result.failures do
        [] -> ""
        failures -> ". Provider errors: " <> Enum.join(failures, "; ")
      end

    {:noreply,
     socket
     |> update(:refreshing, &MapSet.delete(&1, library_id))
     |> put_flash(
       if(result.failures == [], do: :info, else: :error),
       "Metadata of #{library_name(socket, library_id)} refreshed: #{counts}#{failures}"
     )}
  end

  def handle_info({:metadata_refresh, library_id, {:failed, message}}, socket) do
    {:noreply,
     socket
     |> update(:refreshing, &MapSet.delete(&1, library_id))
     |> put_flash(:error, "Refreshing #{library_name(socket, library_id)} failed: #{message}")}
  end

  defp library_entry(socket, library_id),
    do: Enum.find(socket.assigns.libraries, &(&1.library.id == library_id))

  defp library_name(socket, library_id) do
    case library_entry(socket, library_id) do
      nil -> "library #{library_id}"
      entry -> entry.library.name
    end
  end

  # Audiobooks are named by their tags and folders: no naming templates.
  defp panels(%{type: :audiobooks}),
    do: [folders: "Folders", automation: "Automation", history: "Scan history"]

  defp panels(_library),
    do: [folders: "Folders", automation: "Automation", naming: "Naming", history: "Scan history"]

  defp library_type(socket, library_id) do
    case library_entry(socket, library_id) do
      nil -> nil
      entry -> entry.library.type
    end
  end

  @impl true
  def handle_event("show_add", _params, socket) do
    form =
      to_form(
        %{
          "type" => "shows",
          "scan_now" => "true",
          "with_naming" => "false",
          "auto_trickplay" => "false"
        },
        as: :library
      )

    {:noreply, assign(socket, :add_form, form)}
  end

  def handle_event("hide_add", _params, socket), do: {:noreply, assign(socket, :add_form, nil)}

  # Re-render as the form changes, so the naming fields follow the type and checkbox.
  def handle_event("change_add", %{"library" => params}, socket) do
    {:noreply, assign(socket, :add_form, to_form(params, as: :library))}
  end

  def handle_event("create", %{"library" => params}, socket) do
    scope = socket.assigns.current_scope

    attrs =
      params
      |> Map.update("roots", [], fn roots ->
        roots |> String.split(",") |> Enum.map(&String.trim/1) |> Enum.reject(&(&1 == ""))
      end)
      |> Map.put(
        "naming",
        if(params["with_naming"] == "true" and params["type"] != "audiobooks",
          do: naming(params)
        )
      )

    with {:ok, library} <- Libraries.create_library(scope, attrs),
         {:ok, _scan} <- maybe_scan(scope, library, params["scan_now"] == "true") do
      {:noreply, socket |> assign(:add_form, nil) |> put_flash(:info, "Library added.") |> load()}
    else
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("toggle_panel", %{"id" => id, "panel" => panel}, socket) do
    id = String.to_integer(id)
    # Map the param to an atom ourselves: never turn arbitrary input into atoms.
    panel =
      Map.fetch!(
        %{
          "folders" => :folders,
          "automation" => :automation,
          "naming" => :naming,
          "history" => :history
        },
        panel
      )

    panels = socket.assigns.panels

    panels =
      if panels[id] == panel, do: Map.delete(panels, id), else: Map.put(panels, id, panel)

    {:noreply, assign(socket, :panels, panels)}
  end

  def handle_event("scan", %{"id" => id}, socket) do
    # The card updates from the {:scan, scan} messages, so there's nothing to reload.
    case Libraries.start_scan(socket.assigns.current_scope, String.to_integer(id)) do
      {:ok, _scan} -> {:noreply, socket}
      {:error, :already_scanning} -> {:noreply, socket}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("refresh_metadata", %{"id" => id}, socket) do
    # The button updates from the {:metadata_refresh, ...} messages.
    case Metadata.refresh_library(socket.assigns.current_scope, String.to_integer(id)) do
      :ok -> {:noreply, socket}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("queue_trickplay", %{"id" => id}, socket) do
    socket.assigns.current_scope
    |> Libraries.queue_trickplay(String.to_integer(id))
    |> case do
      {:ok, 0} ->
        {:noreply, put_flash(socket, :info, "Everything has thumbnails or is queued.")}

      {:ok, n} ->
        {:noreply, put_flash(socket, :info, "Queued #{n} files. See Tasks for progress.")}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("add_root", %{"library_id" => id, "root" => %{"path" => path}}, socket) do
    socket.assigns.current_scope
    |> Libraries.add_root(String.to_integer(id), String.trim(path))
    |> reply(socket, "Folder added.")
  end

  def handle_event("remove_root", %{"id" => id, "root" => root}, socket) do
    socket.assigns.current_scope
    |> Libraries.remove_root(String.to_integer(id), String.to_integer(root))
    |> reply(socket, "Folder removed.")
  end

  def handle_event("save_automation", %{"library_id" => id, "automation" => params}, socket) do
    attrs = %{
      scan_interval_minutes: parse_id(params["scan_interval_minutes"]),
      auto_trickplay: params["auto_trickplay"] == "true"
    }

    socket.assigns.current_scope
    |> Libraries.update_automation(String.to_integer(id), attrs)
    |> reply(socket, "Saved.")
  end

  # The name's double-click (the .RenameOnDoubleClick hook) turns it into a text box.
  def handle_event("start_rename", %{"id" => id}, socket) when is_integer(id),
    do: {:noreply, assign(socket, :renaming, id)}

  def handle_event("cancel_rename", _params, socket),
    do: {:noreply, assign(socket, :renaming, nil)}

  def handle_event("rename", %{"library_id" => id, "library" => params}, socket) do
    socket.assigns.current_scope
    |> Libraries.rename_library(String.to_integer(id), params)
    |> reply(assign(socket, :renaming, nil), "Renamed.")
  end

  def handle_event("delete", %{"id" => id}, socket) do
    id = String.to_integer(id)

    case Libraries.delete_library(socket.assigns.current_scope, id) do
      {:ok, library} ->
        {:noreply,
         socket
         |> update(:panels, &Map.delete(&1, id))
         |> put_flash(:info, "Deleted #{library.name}.")
         |> load()}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("save_naming", %{"library_id" => id, "naming" => params}, socket) do
    socket.assigns.current_scope
    |> Libraries.update_naming(String.to_integer(id), naming(params))
    |> reply(socket, "Templates saved.")
  end

  defp maybe_scan(_scope, library, false), do: {:ok, library}
  defp maybe_scan(scope, library, true), do: Libraries.start_scan(scope, library.id)

  # The naming templates from form params; blank ones are nil.
  defp naming(params) do
    Map.new(@naming_fields, fn {key, _label, _placeholder, _type} ->
      value = String.trim(params[to_string(key)] || "")
      {key, if(value == "", do: nil, else: value)}
    end)
  end

  defp reply({:error, reason}, socket, _message),
    do: {:noreply, put_flash(socket, :error, error_message(reason))}

  defp reply(_ok, socket, message),
    do: {:noreply, socket |> put_flash(:info, message) |> load()}

  # "Movies · 412 titles · scans every hour · trickplay"
  defp summary(%{library: library, titles: titles}) do
    [
      if(library.type == :shows, do: "TV shows", else: "Movies"),
      pluralize(titles, "title"),
      library.scan_interval_minutes && "scans #{interval_label(library.scan_interval_minutes)}",
      library.auto_trickplay && "trickplay"
    ]
    |> Enum.filter(& &1)
    |> Enum.join(" · ")
  end
end
