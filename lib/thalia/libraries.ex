defmodule Thalia.Libraries do
  @moduledoc """
  Managing libraries (admin): adding them, their folders, scans, timed scans
  and naming templates. See `Thalia.Media.Library` and `Thalia.Libraries.Scan`.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.

  ## Live progress

  The admin pages call `subscribe_scans/0` and expect `{:scan, %Scan{}}`
  messages. The subscription below is real (plain `Phoenix.PubSub`); your
  scanner just has to `broadcast_scan/1` as it goes. The API's
  `/api/v1/scans/events` server-sent events can subscribe the same way.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Libraries.Scan
  alias Thalia.Media.Library
  alias Thalia.Stub

  @scans_topic "scans"

  @typedoc "A library with its recent scans, for the admin page."
  @type admin_library :: %{library: Library.t(), scans: [Scan.t()], titles: non_neg_integer()}

  @doc "Every library with its newest scans first (at most 20)."
  @spec list_admin_libraries(Scope.t()) :: [admin_library()]
  def list_admin_libraries(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  Adds a library (the API's `CreateLibrary`). `attrs` has `"name"`, `"type"`
  ("movies" or "shows"), `"roots"` (absolute paths that don't overlap another
  library), and optionally `"naming"`, `"scan_interval_minutes"` (5..525600,
  or nil) and `"auto_trickplay"`.
  """
  @spec create_library(Scope.t(), map()) ::
          {:ok, Library.t()} | {:error, :not_implemented | Ecto.Changeset.t()}
  def create_library(%Scope{} = _scope, _attrs), do: Stub.not_implemented()

  @spec add_root(Scope.t(), integer(), String.t()) ::
          {:ok, Library.t()} | {:error, :not_implemented | :not_found | Ecto.Changeset.t()}
  def add_root(%Scope{} = _scope, _library_id, _path), do: Stub.not_implemented()

  @doc "Removes a folder; its files leave the library at the next scan, which this starts."
  @spec remove_root(Scope.t(), integer(), integer()) ::
          {:ok, Library.t()} | {:error, :not_implemented | :not_found}
  def remove_root(%Scope{} = _scope, _library_id, _root_id), do: Stub.not_implemented()

  @doc """
  Timed scans and automatic trickplay (the API's `LibrarySettings`). Replaced
  as a whole: `%{scan_interval_minutes: nil | 5..525600, auto_trickplay: boolean}`.
  """
  @spec update_automation(Scope.t(), integer(), map()) ::
          {:ok, Library.t()} | {:error, :not_implemented | :not_found | Ecto.Changeset.t()}
  def update_automation(%Scope{} = _scope, _library_id, _attrs), do: Stub.not_implemented()

  @spec update_naming(Scope.t(), integer(), Library.naming()) ::
          {:ok, Library.t()} | {:error, :not_implemented | :not_found | Ecto.Changeset.t()}
  def update_naming(%Scope{} = _scope, _library_id, _naming), do: Stub.not_implemented()

  @doc "Queues a scan. `{:error, :already_scanning}` when one is queued or running."
  @spec start_scan(Scope.t(), integer()) ::
          {:ok, Scan.t()} | {:error, :not_implemented | :not_found | :already_scanning}
  def start_scan(%Scope{} = _scope, _library_id), do: Stub.not_implemented()

  @doc """
  Queues trickplay (seek-bar thumbnails) for the library's files that have
  none. Returns how many files were queued (0 when all are made or queued).
  """
  @spec queue_trickplay(Scope.t(), integer()) ::
          {:ok, non_neg_integer()} | {:error, :not_implemented | :not_found}
  def queue_trickplay(%Scope{} = _scope, _library_id), do: Stub.not_implemented()

  @doc "Subscribes the caller to `{:scan, %Scan{}}` messages."
  def subscribe_scans do
    Phoenix.PubSub.subscribe(Thalia.PubSub, @scans_topic)
  end

  @doc "Tells subscribers a scan changed. Call this from the scanner."
  def broadcast_scan(%Scan{} = scan) do
    Phoenix.PubSub.broadcast(Thalia.PubSub, @scans_topic, {:scan, scan})
  end
end
