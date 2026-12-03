defmodule Thalia.Libraries.Scan do
  @moduledoc """
  One scan of a library: walking its folders, probing new and changed files,
  and reading keyframes. Renders as the API's `Scan` schema.
  """

  use Ecto.Schema

  alias Thalia.Media.Library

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
  # keyframes_*: files whose keyframes were read (see Thalia.Keyframes); the scan stays
  # :running until they are.
  # error: why a failed or cancelled scan stopped.
  schema "scans" do
    belongs_to :library, Library

    field :status, Ecto.Enum,
      values: [:queued, :running, :completed, :failed, :cancelled],
      default: :queued

    field :queued_at, :utc_datetime_usec
    field :started_at, :utc_datetime_usec
    field :finished_at, :utc_datetime_usec
    field :files_found, :integer, default: 0
    field :files_added, :integer, default: 0
    field :files_updated, :integer, default: 0
    field :files_unchanged, :integer, default: 0
    field :files_removed, :integer, default: 0
    field :files_failed, :integer, default: 0
    field :keyframes_total, :integer, default: 0
    field :keyframes_done, :integer, default: 0
    field :error, :string
  end
end
