defmodule Thalia.Libraries do
  @moduledoc """
  Managing libraries (admin): adding them, their folders, scans, timed scans
  and naming templates.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.

  A scan is a map:

      %{
        id: 7,
        library_id: 1,
        status: :queued | :running | :completed | :failed | :cancelled,
        queued_at: ~U[...], started_at: ~U[...] | nil, finished_at: ~U[...] | nil,
        files_found: 0, files_added: 0, files_updated: 0, files_unchanged: 0,
        files_removed: 0, files_failed: 0,
        error: nil
      }

  ## Live progress

  The admin pages call `subscribe_scans/0` and expect `{:scan, scan}`
  messages. The subscription below is real (it is plain `Phoenix.PubSub`);
  your scanner just has to `broadcast_scan/1` as it goes.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub
  alias Thalia.Media.Library

  @scans_topic "scans"

  @typedoc "A library with its recent scans, for the admin page."
  @type admin_library :: %{library: Library.t(), scans: [map()], titles: non_neg_integer()}

  @doc "Every library with its newest scans first (at most 20)."
  @spec list_admin_libraries(Scope.t()) :: [admin_library()]
  def list_admin_libraries(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  Adds a library. `attrs` has `"name"`, `"type"` ("movies" or "shows"),
  `"roots"` (a list of paths), `"scan_interval_minutes"` and `"auto_trickplay"`.
  """
  @spec create_library(Scope.t(), map()) :: {:ok, Library.t()} | {:error, term()}
  def create_library(%Scope{} = _scope, _attrs), do: Stub.not_implemented()

  @spec add_root(Scope.t(), integer(), String.t()) :: {:ok, Library.t()} | {:error, term()}
  def add_root(%Scope{} = _scope, _library_id, _path), do: Stub.not_implemented()

  @doc "Removes a folder; its files leave the library at the next scan."
  @spec remove_root(Scope.t(), integer(), integer()) :: {:ok, Library.t()} | {:error, term()}
  def remove_root(%Scope{} = _scope, _library_id, _root_id), do: Stub.not_implemented()

  @doc "Timed scans and automatic trickplay."
  @spec update_automation(Scope.t(), integer(), map()) :: {:ok, Library.t()} | {:error, term()}
  def update_automation(%Scope{} = _scope, _library_id, _attrs), do: Stub.not_implemented()

  @spec update_naming(Scope.t(), integer(), Library.naming()) ::
          {:ok, Library.t()} | {:error, term()}
  def update_naming(%Scope{} = _scope, _library_id, _naming), do: Stub.not_implemented()

  @doc "Queues a scan. `{:error, :already_scanning}` when one is queued or running."
  @spec start_scan(Scope.t(), integer()) :: {:ok, map()} | {:error, term()}
  def start_scan(%Scope{} = _scope, _library_id), do: Stub.not_implemented()

  @doc "Queues trickplay (seek-bar thumbnails) for files in the library that have none."
  @spec queue_trickplay(Scope.t(), integer()) :: :ok | {:error, term()}
  def queue_trickplay(%Scope{} = _scope, _library_id), do: Stub.not_implemented()

  @doc "Subscribes the caller to `{:scan, scan}` messages."
  def subscribe_scans do
    Phoenix.PubSub.subscribe(Thalia.PubSub, @scans_topic)
  end

  @doc "Tells subscribers a scan changed. Call this from the scanner."
  def broadcast_scan(scan) do
    Phoenix.PubSub.broadcast(Thalia.PubSub, @scans_topic, {:scan, scan})
  end
end
