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

  import Ecto.Query
  import Ecto.Changeset, only: [get_field: 2, get_change: 2, add_error: 4]

  alias Thalia.Accounts.Scope
  alias Thalia.Libraries.Scan
  alias Thalia.Media.Library
  alias Thalia.Stub
  alias Thalia.Scanner

  alias Thalia.Repo
  alias Thalia.Media.LibraryRoot

  @scans_topic "scans"

  @typedoc "A library with its recent scans, for the admin page."
  @type admin_library :: %{library: Library.t(), scans: [Scan.t()], titles: non_neg_integer()}

  @doc "Every library with its newest scans first (at most 20)."
  @spec list_admin_libraries(Scope.t()) :: [admin_library()]
  def list_admin_libraries(%Scope{} = _scope) do
    live_by_library = Enum.group_by(Scanner.list_scans(), & &1.library_id)

    from(l in Library, order_by: l.name, preload: :roots)
    |> Repo.all()
    |> Enum.map(fn library ->
      live = Map.get(live_by_library, library.id, [])
      %{library: library, scans: recent_scans(library.id, live), titles: 0}
    end)
  end

  @recent_scans 20

  # Saved scans merged with the scanner's queued and running ones, newest first.
  # The scanner's copy wins: its counters are fresher than the saved row.
  defp recent_scans(library_id, live) do
    live_ids = Enum.map(live, & &1.id)

    saved =
      from(s in Scan,
        where: s.library_id == ^library_id and s.id not in ^live_ids,
        order_by: [desc: s.queued_at],
        limit: @recent_scans
      )
      |> Repo.all()

    (live ++ saved)
    |> Enum.sort_by(& &1.queued_at, {:desc, DateTime})
    |> Enum.take(@recent_scans)
  end

  @doc """
  Adds a library (the API's `CreateLibrary`). `attrs` has `"name"`, `"type"`
  ("movies" or "shows"), `"roots"` (absolute paths that don't overlap another
  library), and optionally `"naming"`, `"scan_interval_minutes"` (5..525600,
  or nil) and `"auto_trickplay"`.
  """
  @spec create_library(Scope.t(), map()) ::
          {:ok, Library.t()} | {:error, :not_implemented | Ecto.Changeset.t()}
  def create_library(%Scope{} = _scope, attrs) do
    attrs = Map.update(attrs, "roots", [], &Enum.map(&1, fn p -> %{"path" => p} end))

    %Library{}
    |> Library.changeset(attrs)
    |> validate_no_overlap()
    |> Repo.insert()
  end

  @doc """
  Adds a folder that doesn't overlap another library's, and starts a scan to
  read it. A scan already queued or running doesn't see it: the next one does.
  """
  @spec add_root(Scope.t(), integer(), String.t()) ::
          {:ok, Library.t()} | {:error, :not_found | Ecto.Changeset.t()}
  def add_root(%Scope{} = _scope, library_id, path) do
    with {:ok, library} <- fetch_library(library_id),
         {:ok, _root} <-
           library
           |> Ecto.build_assoc(:roots)
           |> LibraryRoot.changeset(%{"path" => path})
           |> validate_root_overlap()
           |> Repo.insert() do
      rescan(library)
    end
  end

  @doc """
  Removes a folder; its files leave the library at the next scan, which this
  starts. A library keeps at least one folder (`:last_root`).
  """
  @spec remove_root(Scope.t(), integer(), integer()) ::
          {:ok, Library.t()} | {:error, :not_found | :last_root}
  def remove_root(%Scope{} = _scope, library_id, root_id) do
    with {:ok, library} <- fetch_library(library_id),
         {:ok, root} <- fetch_root(library, root_id),
         :ok <- keep_one_root(library) do
      Repo.delete!(root)
      rescan(library)
    end
  end

  @doc """
  Timed scans and automatic trickplay (the API's `LibrarySettings`). Replaced
  as a whole: `%{scan_interval_minutes: nil | 5..525600, auto_trickplay: boolean}`.
  """
  @spec update_automation(Scope.t(), integer(), map()) ::
          {:ok, Library.t()} | {:error, :not_found | Ecto.Changeset.t()}
  def update_automation(%Scope{} = _scope, library_id, attrs) do
    with {:ok, library} <- fetch_library(library_id) do
      library |> Library.automation_changeset(attrs) |> Repo.update()
    end
  end

  @doc """
  Replaces the naming templates (nil for none). Each must compile and capture what its
  folder or file names (see `Thalia.Media.LibraryNaming`). The next scan uses them.
  """
  @spec update_naming(Scope.t(), integer(), Library.naming() | nil) ::
          {:ok, Library.t()} | {:error, :not_found | Ecto.Changeset.t()}
  def update_naming(%Scope{} = _scope, library_id, naming) do
    with {:ok, library} <- fetch_library(library_id) do
      library |> Library.naming_changeset(naming) |> Repo.update()
    end
  end

  @doc "Queues a scan. `{:error, :already_scanning}` when one is queued or running."
  @spec start_scan(Scope.t(), integer()) ::
          {:ok, Scan.t()} | {:error, :not_implemented | :not_found | :already_scanning}
  def start_scan(%Scope{} = _scope, library_id), do: Scanner.start_scan(library_id)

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

  defp fetch_library(library_id) do
    case Repo.get(Library, library_id) do
      nil -> {:error, :not_found}
      library -> {:ok, Repo.preload(library, :roots)}
    end
  end

  defp fetch_root(%Library{roots: roots}, root_id) do
    case Enum.find(roots, &(&1.id == root_id)) do
      nil -> {:error, :not_found}
      root -> {:ok, root}
    end
  end

  defp keep_one_root(%Library{roots: [_only]}), do: {:error, :last_root}
  defp keep_one_root(%Library{}), do: :ok

  # Scans a library whose folders changed, and returns it with its folders now.
  # A scan already queued or running is fine: the folders are saved either way.
  defp rescan(%Library{} = library) do
    case Scanner.start_scan(library.id) do
      {:ok, %Scan{}} -> :ok
      {:error, :already_scanning} -> :ok
    end

    {:ok, Repo.preload(library, :roots, force: true)}
  end

  defp validate_root_overlap(changeset) do
    case get_change(changeset, :path) do
      nil ->
        changeset

      path ->
        from(r in LibraryRoot, select: r.path)
        |> Repo.all()
        |> Enum.filter(&overlap?(path, &1))
        |> Enum.reduce(changeset, fn other, acc ->
          add_error(acc, :path, "#{path} overlaps #{other}", validation: :overlap)
        end)
    end
  end

  defp overlap?(a, b) do
    {a, b} = {Path.split(a), Path.split(b)}
    List.starts_with?(a, b) or List.starts_with?(b, a)
  end

  defp validate_no_overlap(changeset) do
    new_paths =
      changeset
      |> get_field(:roots)
      |> Enum.map(& &1.path)
      |> Enum.reject(&is_nil/1)

    existing = Repo.all(from r in LibraryRoot, select: r.path)

    new_paths
    |> Enum.with_index()
    |> Enum.flat_map(fn {path, i} ->
      (existing ++ Enum.take(new_paths, i))
      |> Enum.filter(&overlap?(path, &1))
      |> Enum.map(&{path, &1})
    end)
    |> Enum.reduce(changeset, fn {path, other}, acc ->
      add_error(acc, :roots, "#{path} overlaps #{other}", validation: :overlap)
    end)
  end
end
