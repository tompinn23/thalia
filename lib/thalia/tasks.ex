defmodule Thalia.Tasks do
  @moduledoc """
  What the server is doing in the background: scans, scheduled scans,
  trickplay thumbnails, and intro/credit detection.

  > #### Stubs {: .warning}
  >
  > `overview/1` reports nothing running.

  The overview is a map:

      %{
        scans: [scan],                 # queued and running, see Thalia.Libraries
        timers: [%{library_id: 1, next_scan_at: ~U[...]}],
        trickplay: %{
          enabled: true,
          queued: 12,
          next: [%{title: "Show", subtitle: "S01E02 · Title"}],
          running: [%{title: "…", subtitle: nil, done: 40, total: 120}],
          batch_done: 3, batch_total: 15,
          failed: [%{title: "…", subtitle: nil, message: "…", at: ~U[...]}]
        },
        segments: %{
          queued: [library_id],
          running: nil | %{library_id: 1, phase: :chapters | :fingerprints,
                           done: 2, total: 10, current: "Show · Season 2"},
          failed: [%{library_id: 1, message: "…", at: ~U[...]}]
        },
        libraries: [Thalia.Media.Library.t()]   # for naming the ones above
      }
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @spec overview(Scope.t()) :: map()
  def overview(%Scope{} = _scope) do
    Stub.reply(%{
      scans: [],
      timers: [],
      trickplay: %{
        enabled: false,
        queued: 0,
        next: [],
        running: [],
        batch_done: 0,
        batch_total: 0,
        failed: []
      },
      segments: %{queued: [], running: nil, failed: []},
      libraries: []
    })
  end

  @doc "Drops every file waiting for trickplay."
  @spec clear_trickplay_queue(Scope.t()) :: :ok | {:error, term()}
  def clear_trickplay_queue(%Scope{} = _scope), do: Stub.not_implemented()
end
