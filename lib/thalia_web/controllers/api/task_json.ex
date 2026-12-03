defmodule ThaliaWeb.API.TaskJSON do
  @moduledoc """
  `Thalia.Tasks.overview/1` as the API's `Tasks`, plus `metadata`: thalia's metadata
  refreshes, which calliope's `Tasks` doesn't have.
  """

  import ThaliaWeb.API.JSONHelpers

  alias ThaliaWeb.API.ScanJSON

  def index(%{tasks: tasks}) do
    %{
      scans: Enum.map(tasks.scans, &ScanJSON.data/1),
      timers:
        Enum.map(
          tasks.timers,
          &%{libraryId: &1.library_id, nextScanAt: datetime(&1.next_scan_at)}
        ),
      trickplay: trickplay(tasks.trickplay),
      segments: segments(tasks.segments),
      metadata: metadata(tasks.metadata)
    }
  end

  def dropped(%{dropped: dropped}), do: %{dropped: dropped}

  defp trickplay(t) do
    %{
      enabled: t.enabled,
      workers: t.workers,
      queued: t.queued,
      next: Enum.map(t.next, &file/1),
      running:
        Enum.map(t.running, fn r ->
          Map.merge(file(r), %{startedAt: datetime(r.started_at), done: r.done, total: r.total})
        end),
      completed: t.completed,
      batchDone: t.batch_done,
      batchTotal: t.batch_total,
      failed:
        Enum.map(t.failed, fn f ->
          Map.merge(file(f), %{path: f.path, message: f.message, at: datetime(f.at)})
        end)
    }
  end

  defp file(f), do: %{fileId: f.file_id, title: f.title, subtitle: f.subtitle}

  defp segments(s) do
    %{
      enabled: s.enabled,
      fingerprints: s.fingerprints,
      queued: s.queued,
      running: s.running && segment_running(s.running),
      completed: s.completed,
      failed: Enum.map(s.failed, &failure/1)
    }
  end

  defp segment_running(r) do
    %{
      libraryId: r.library_id,
      startedAt: datetime(r.started_at),
      phase: enum(r.phase),
      done: r.done,
      total: r.total,
      current: r.current
    }
  end

  defp metadata(m) do
    %{
      running:
        Enum.map(m.running, fn r ->
          %{
            libraryId: r.library_id,
            startedAt: datetime(r.started_at),
            done: r.done,
            total: r.total
          }
        end),
      failed: Enum.map(m.failed, &failure/1)
    }
  end

  defp failure(f), do: %{libraryId: f.library_id, message: f.message, at: datetime(f.at)}
end
