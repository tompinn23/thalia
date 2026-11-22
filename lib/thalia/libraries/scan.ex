defmodule Thalia.Libraries.Scan do
  @moduledoc """
  One scan of a library: walking its folders, probing new and changed files,
  and (movie libraries) reading keyframes. Renders as the API's `Scan` schema.
  """

  @type status :: :queued | :running | :completed | :failed | :cancelled

  @type t :: %__MODULE__{
          id: integer(),
          library_id: integer(),
          status: status(),
          queued_at: DateTime.t() | nil,
          started_at: DateTime.t() | nil,
          finished_at: DateTime.t() | nil,
          files_found: non_neg_integer(),
          files_added: non_neg_integer(),
          files_updated: non_neg_integer(),
          files_unchanged: non_neg_integer(),
          files_removed: non_neg_integer(),
          files_failed: non_neg_integer(),
          keyframes_total: non_neg_integer(),
          keyframes_done: non_neg_integer(),
          error: String.t() | nil
        }

  # files_found: known once the folder walk is done.
  # files_updated: changed on disk, or probed by an older probe version.
  # files_failed: couldn't be probed; retried only when the file changes.
  # keyframes_*: movie libraries; the scan stays :running until they're read.
  # error: why a failed or cancelled scan stopped.
  defstruct id: nil,
            library_id: nil,
            status: :queued,
            queued_at: nil,
            started_at: nil,
            finished_at: nil,
            files_found: 0,
            files_added: 0,
            files_updated: 0,
            files_unchanged: 0,
            files_removed: 0,
            files_failed: 0,
            keyframes_total: 0,
            keyframes_done: 0,
            error: nil
end
