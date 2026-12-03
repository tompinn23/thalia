defmodule Thalia.Transcode do
  @moduledoc """
  HLS sessions for remuxes and transcodes: each a `Thalia.Transcode.Session` process, under
  the `Thalia.Transcode.Sessions` supervisor, found by id in `Thalia.Transcode.Registry`.

  A session is its owner's (and admins'): to anyone else it doesn't exist. Its segments go in
  `<data_dir>/transcodes/<id>`, deleted when it closes.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Media.{FileKeyframes, MediaFile}
  alias Thalia.Playback.Decision
  alias Thalia.Keyframes
  alias Thalia.Transcode.{Capabilities, Plan, Segmenting, Session}

  require Logger

  @doc """
  What the server can do, for `Thalia.Playback.Decider`: the codecs it encodes to, and whether
  it paints text subtitles in (ffmpeg's libass `subtitles` filter).
  """
  @spec capabilities() :: %{encoders: MapSet.t(String.t()), burns_text: boolean()}
  def capabilities do
    capabilities = Capabilities.get()

    %{
      encoders: capabilities.encoders |> Map.keys() |> MapSet.new(),
      burns_text: Capabilities.filter?(capabilities, "subtitles")
    }
  end

  @doc """
  Starts a session streaming `decision` (a remux or transcode of `file`) from `start_ms`, its
  first segments already being written. `burn_text` is the ASS file and fonts folder of a text
  subtitle the decision burns in (`Thalia.Subtitles.burn_files/3`), else nil. A remux cuts copied video at its keyframes, which the
  library scan stored (`Thalia.Keyframes`); a file the scan hasn't read yet is read now. When
  they came from the container's index, the session checks them against what ffmpeg cuts.
  """
  @spec start_session(
          Scope.t(),
          MediaFile.t(),
          Decision.t(),
          Plan.burn_text() | nil,
          non_neg_integer()
        ) ::
          {:ok, String.t()}
          | {:error, {:unavailable, String.t()}}
          | {:error, {:open_failed | :no_stream_info | :read_failed, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def start_session(
        %Scope{} = scope,
        %MediaFile{} = file,
        %Decision{method: method} = decision,
        burn_text,
        start_ms
      )
      when method in [:remux, :transcode] do
    with {:ok, boundaries, index_keyframes} <- boundaries(file, decision) do
      id = Ecto.UUID.generate()

      {:ok, _pid} =
        DynamicSupervisor.start_child(
          Thalia.Transcode.Sessions,
          {Session,
           id: id,
           owner_id: scope.user.id,
           file: file,
           decision: decision,
           burn_text: burn_text,
           boundaries: boundaries,
           index_keyframes: index_keyframes,
           start_ms: start_ms,
           dir: Path.join([Application.fetch_env!(:thalia, :data_dir), "transcodes", id]),
           capabilities: Capabilities.get()}
        )

      {:ok, id}
    end
  end

  # The copied video's keyframes, else a fixed grid over the duration; and the stored keyframes
  # when they came from the container's index, for the session to check.
  defp boundaries(%MediaFile{duration_ms: duration}, _decision) when not is_integer(duration),
    do:
      {:error,
       {:unavailable, "The file's length isn't known, so it can't be streamed in segments"}}

  defp boundaries(file, %Decision{video: %{copy: true, stream_index: index}}) do
    started = System.monotonic_time(:millisecond)

    case Keyframes.fetch(file, index) do
      {:ok, %FileKeyframes{keyframes_ms: []}} ->
        {:error, {:unavailable, "The video has no keyframes to cut it at"}}

      {:ok, %FileKeyframes{keyframes_ms: keyframes, source: source} = stored} ->
        boundaries =
          Enum.filter(Segmenting.keyframe_boundaries(keyframes), &(&1 < file.duration_ms))

        Logger.info(
          "#{file.path}: #{length(keyframes)} keyframes of stream #{index} (from its #{source}, " <>
            "#{System.monotonic_time(:millisecond) - started} ms), cut into " <>
            "#{length(boundaries)} segments"
        )

        {:ok, boundaries, if(source == :index, do: stored)}

      error ->
        error
    end
  end

  defp boundaries(file, _decision) do
    boundaries = Segmenting.grid_boundaries(file.duration_ms)

    Logger.info(
      "#{file.path}: encoded, so cut on a fixed grid into #{length(boundaries)} segments"
    )

    {:ok, boundaries, nil}
  end

  @doc """
  Deletes every session's segments. For startup, before any session exists: what's there is
  left by a server that stopped without closing its sessions (a crash, a killed VM).
  """
  @spec sweep() :: :ok
  def sweep do
    dir = Path.join(Application.fetch_env!(:thalia, :data_dir), "transcodes")

    case File.ls(dir) do
      {:ok, []} ->
        :ok

      {:ok, left} ->
        Logger.info("Deleting #{length(left)} transcode session(s) left from the last run")
        Enum.each(left, &File.rm_rf!(Path.join(dir, &1)))

      {:error, :enoent} ->
        :ok
    end
  end

  @doc "The session's process, when it exists and `scope` may use it."
  @spec get_session(Scope.t(), String.t()) :: {:ok, pid()} | {:error, :not_found}
  def get_session(%Scope{} = scope, id) do
    case Registry.lookup(Thalia.Transcode.Registry, id) do
      [{pid, owner_id}] ->
        if owner_id == scope.user.id or Scope.admin?(scope),
          do: {:ok, pid},
          else: {:error, :not_found}

      [] ->
        {:error, :not_found}
    end
  end

  @doc "Ends a session: its ffmpeg is stopped and its segments deleted."
  @spec close_session(Scope.t(), String.t()) :: :ok | {:error, :not_found}
  def close_session(%Scope{} = scope, id) do
    with {:ok, pid} <- get_session(scope, id) do
      case DynamicSupervisor.terminate_child(Thalia.Transcode.Sessions, pid) do
        :ok -> :ok
        {:error, :not_found} -> {:error, :not_found}
      end
    end
  end
end
