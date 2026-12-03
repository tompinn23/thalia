defmodule ThaliaWeb.API.ScanJSON do
  @moduledoc "`Thalia.Libraries.Scan` as the API's `Scan`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Libraries.Scan

  def index(%{scans: scans}), do: Enum.map(scans, &data/1)
  def show(%{scan: scan}), do: data(scan)

  def data(%Scan{} = scan) do
    %{
      id: scan.id,
      libraryId: scan.library_id,
      status: enum(scan.status),
      queuedAt: datetime(scan.queued_at),
      startedAt: datetime(scan.started_at),
      finishedAt: datetime(scan.finished_at),
      filesFound: scan.files_found,
      filesAdded: scan.files_added,
      filesUpdated: scan.files_updated,
      filesUnchanged: scan.files_unchanged,
      filesRemoved: scan.files_removed,
      filesFailed: scan.files_failed,
      keyframesTotal: scan.keyframes_total,
      keyframesDone: scan.keyframes_done,
      error: scan.error
    }
  end
end
