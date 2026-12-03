defmodule Thalia.Tasks do
  @moduledoc """
  What the server is doing in the background: scans, scheduled scans, metadata
  refreshes, trickplay thumbnails, and intro/credit detection. The overview is the API's
  `Tasks` schema, plus `libraries` so the page can name them.

      %{
        scans: [%Thalia.Libraries.Scan{}],          # queued and running, oldest first
        timers: [%{library_id: 1, next_scan_at: ~U[...]}],   # soonest first
        metadata: %{
          running: [%{library_id: 1, started_at: ~U[...], done: 40, total: 120}],  # titles
          failed: [%{library_id: 1, message: "…", at: ~U[...]}]
        },
        trickplay: %{
          enabled: true,          # false: trickplay is off, nothing is queued or made
          workers: 2,             # files made at once, at most
          queued: 12,
          next: [%{file_id: 9, title: "Show", subtitle: "S01E02 · Title"}],
          running: [%{file_id: 7, title: "…", subtitle: nil, started_at: ~U[...], done: 40, total: 120}],
          completed: 310,         # since the server started
          batch_done: 3,          # of the files queued since the queue last ran dry
          batch_total: 15,
          failed: [%{file_id: 3, title: "…", subtitle: nil, path: "/…", message: "…", at: ~U[...]}]
        },
        segments: %{
          enabled: true,
          fingerprints: true,     # false: ffmpeg has no chromaprint, only chapter titles are used
          queued: [library_id],
          running: nil | %{library_id: 1, started_at: ~U[...], phase: :chapters | :fingerprints,
                           done: 2, total: 10, current: "Show · Season 2" | nil},
          completed: 4,
          failed: [%{library_id: 1, message: "…", at: ~U[...]}]
        },
        libraries: [%Thalia.Media.Library{}]
      }
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Media.Library
  alias Thalia.Repo
  alias Thalia.Scanner
  alias Thalia.Segments
  alias Thalia.Trickplay

  @type trickplay_file :: %{file_id: integer(), title: String.t(), subtitle: String.t() | nil}

  @type overview :: %{
          scans: [Thalia.Libraries.Scan.t()],
          timers: [%{library_id: integer(), next_scan_at: DateTime.t()}],
          metadata: %{
            running: [Thalia.Metadata.Refresher.running()],
            failed: [Thalia.Metadata.Refresher.failure()]
          },
          trickplay: %{
            enabled: boolean(),
            workers: non_neg_integer(),
            queued: non_neg_integer(),
            next: [trickplay_file()],
            running: [
              %{
                file_id: integer(),
                title: String.t(),
                subtitle: String.t() | nil,
                started_at: DateTime.t(),
                done: non_neg_integer(),
                total: non_neg_integer()
              }
            ],
            completed: non_neg_integer(),
            batch_done: non_neg_integer(),
            batch_total: non_neg_integer(),
            failed: [
              %{
                file_id: integer(),
                title: String.t(),
                subtitle: String.t() | nil,
                path: String.t(),
                message: String.t(),
                at: DateTime.t()
              }
            ]
          },
          segments: %{
            enabled: boolean(),
            fingerprints: boolean(),
            queued: [integer()],
            running:
              nil
              | %{
                  library_id: integer(),
                  started_at: DateTime.t(),
                  phase: :chapters | :fingerprints,
                  done: non_neg_integer(),
                  total: non_neg_integer(),
                  current: String.t() | nil
                },
            completed: non_neg_integer(),
            failed: [%{library_id: integer(), message: String.t(), at: DateTime.t()}]
          },
          libraries: [Thalia.Media.Library.t()]
        }

  @spec overview(Scope.t()) :: overview()
  def overview(%Scope{} = _scope) do
    %{
      scans: Enum.sort_by(Scanner.list_scans(), & &1.queued_at, DateTime),
      timers: Scanner.Timer.timers(),
      metadata: Thalia.Metadata.Refresher.status(),
      trickplay: Trickplay.Queue.status(),
      segments: Segments.Queue.status(),
      libraries: Repo.all(Library)
    }
  end

  @doc "Drops every file waiting for trickplay. Returns how many were dropped."
  @spec clear_trickplay_queue(Scope.t()) :: non_neg_integer()
  def clear_trickplay_queue(%Scope{} = _scope), do: Trickplay.Queue.clear()
end
