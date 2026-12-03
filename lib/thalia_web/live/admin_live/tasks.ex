defmodule ThaliaWeb.AdminLive.Tasks do
  @moduledoc """
  What the server is doing in the background. Reloads every few seconds
  while open, and straight away when a scan changes.
  """
  use ThaliaWeb, :live_view

  alias Thalia.{Libraries, Tasks}

  @refresh_ms 3000
  @waiting_shown 5

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="tasks" title="Tasks">
        <.task_card
          :for={scan <- @tasks.scans}
          kind="Scan"
          title={library_name(@tasks, scan.library_id)}
          meta={scan_detail(scan)}
          bar={scan_fraction(scan)}
        />
        <.task_card
          :for={refresh <- @tasks.metadata.running}
          kind="Metadata refresh"
          title={library_name(@tasks, refresh.library_id)}
          meta={refresh_detail(refresh)}
          bar={fraction(refresh.done, refresh.total)}
        />
        <.task_card
          :if={@tasks.segments.running}
          kind="Intros and credits"
          title={library_name(@tasks, @tasks.segments.running.library_id)}
          meta={segment_detail(@tasks.segments.running)}
          bar={fraction(@tasks.segments.running.done, @tasks.segments.running.total)}
        >
          <.meta :if={@tasks.segments.running.current} class="mt-2">
            {@tasks.segments.running.current}
          </.meta>
        </.task_card>

        <.task_card
          :for={id <- @tasks.segments.queued}
          kind="Intros and credits"
          title={library_name(@tasks, id)}
          meta="Waiting"
        />
        <.task_card
          :if={trickplay_busy?(@tasks.trickplay)}
          kind="Trickplay"
          title={"#{@tasks.trickplay.batch_done} of #{@tasks.trickplay.batch_total} files"}
          bar={fraction(@tasks.trickplay.batch_done, @tasks.trickplay.batch_total)}
        >
          <:action>
            <.button
              id="clear-trickplay"
              variant="ghost"
              size="sm"
              phx-click="clear_trickplay"
              data-confirm={"Drop #{@tasks.trickplay.queued} waiting?"}
            >
              Clear queue
            </.button>
          </:action>

          <ul :if={@tasks.trickplay.running != []} class="mt-3 space-y-2">
            <li :for={file <- @tasks.trickplay.running} class="text-sm">
              <div class="flex justify-between gap-2">
                <span>{file.title}<span :if={file.subtitle} class="text-muted"> · {file.subtitle}</span></span>
                <span class="text-muted">{percent(fraction(file.done, file.total))}</span>
              </div>
              <.progress_bar value={fraction(file.done, file.total)} class="mt-1" />
            </li>
          </ul>

          <ul :if={@waiting != []} class="mt-3 text-sm text-muted">
            <li :for={file <- @waiting}>
              {file.title}<span :if={file.subtitle}> · {file.subtitle}</span>
            </li>

            <li :if={@tasks.trickplay.queued > length(@waiting)}>
              and {@tasks.trickplay.queued - length(@waiting)} more
            </li>
          </ul>
        </.task_card>

        <.task_card
          :for={timer <- @tasks.timers}
          kind="Scheduled scan"
          title={library_name(@tasks, timer.library_id)}
          meta={"next #{ago(timer.next_scan_at)}"}
        />
        <.task_card
          :for={failure <- @tasks.metadata.failed}
          kind="Metadata refresh failed"
          title={library_name(@tasks, failure.library_id)}
          meta={ago(failure.at)}
          error={failure.message}
        />
        <.task_card
          :for={failure <- @tasks.segments.failed}
          kind="Intros and credits failed"
          title={library_name(@tasks, failure.library_id)}
          meta={ago(failure.at)}
          error={failure.message}
        />
        <.task_card
          :for={failure <- @tasks.trickplay.failed}
          kind="Trickplay failed"
          title={
            if failure.subtitle, do: "#{failure.title} · #{failure.subtitle}", else: failure.title
          }
          meta={ago(failure.at)}
          error={failure.message}
        />
        <.empty :if={idle?(@tasks)} id="tasks-idle">Nothing running.</.empty>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    if connected?(socket) do
      Libraries.subscribe_scans()
      :timer.send_interval(@refresh_ms, :refresh)
    end

    {:ok, socket |> assign(:page_title, "Tasks") |> load()}
  end

  @impl true
  def handle_info(:refresh, socket), do: {:noreply, load(socket)}
  def handle_info({:scan, _scan}, socket), do: {:noreply, load(socket)}

  @impl true
  def handle_event("clear_trickplay", _params, socket) do
    dropped = Tasks.clear_trickplay_queue(socket.assigns.current_scope)
    {:noreply, socket |> put_flash(:info, "Dropped #{dropped}.") |> load()}
  end

  defp load(socket) do
    tasks = Tasks.overview(socket.assigns.current_scope)
    assign(socket, tasks: tasks, waiting: Enum.take(tasks.trickplay.next, @waiting_shown))
  end

  defp library_name(tasks, id) do
    case Enum.find(tasks.libraries, &(&1.id == id)) do
      nil -> "Library #{id}"
      library -> library.name
    end
  end

  defp processed(scan),
    do: scan.files_added + scan.files_updated + scan.files_unchanged + scan.files_failed

  defp scan_detail(%{status: :queued} = scan), do: "Waiting · queued #{ago(scan.queued_at)}"
  defp scan_detail(%{files_found: 0}), do: "Looking for files…"
  defp scan_detail(scan), do: "#{processed(scan)} of #{scan.files_found} files"

  defp scan_fraction(%{status: :running} = scan), do: fraction(processed(scan), scan.files_found)
  defp scan_fraction(_scan), do: nil

  defp refresh_detail(%{total: 0}), do: "Starting…"
  defp refresh_detail(%{done: done, total: total}), do: "#{done} of #{total} titles"

  defp segment_detail(%{phase: phase, done: done, total: total}) do
    {name, unit} =
      if phase == :chapters, do: {"Chapters", "files"}, else: {"Fingerprints", "seasons"}

    if total > 0, do: "#{name} · #{done} of #{total} #{unit}", else: "#{name}…"
  end

  defp fraction(_done, 0), do: nil
  defp fraction(done, total), do: done / total

  defp percent(nil), do: nil
  defp percent(f), do: "#{floor(f * 100)}%"

  defp trickplay_busy?(t), do: t.enabled and (t.running != [] or t.queued > 0)

  defp idle?(tasks) do
    tasks.scans == [] and tasks.timers == [] and tasks.metadata.running == [] and
      tasks.metadata.failed == [] and not trickplay_busy?(tasks.trickplay) and
      tasks.trickplay.failed == [] and tasks.segments.running == nil and
      tasks.segments.queued == [] and tasks.segments.failed == []
  end
end
