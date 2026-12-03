defmodule Thalia.ChapterImages.Queue do
  @moduledoc """
  Makes chapter pictures (`Thalia.ChapterImages`) in the background, one file at a time, so a
  request never waits for ffmpeg: the first request for a file's chapters queues it. A file
  ffmpeg failed on isn't tried again until it changes or the server restarts.
  """
  use GenServer

  require Logger

  alias Thalia.ChapterImages
  alias Thalia.Media.MediaFile

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc """
  Queues the file's pictures, unless they're made, can't be made, are queued or being made, or
  failed for the file as it is now.
  """
  @spec ensure(MediaFile.t()) :: :ok
  def ensure(%MediaFile{} = file) do
    if ChapterImages.enabled?() and ChapterImages.possible?(file) and
         not ChapterImages.ready?(file),
       do: GenServer.cast(__MODULE__, {:queue, file}),
       else: :ok
  end

  @impl true
  def init(:ok),
    do: {:ok, %{queue: :queue.new(), queued: MapSet.new(), running: nil, failed: MapSet.new()}}

  @impl true
  def handle_cast({:queue, file}, state) do
    if MapSet.member?(state.queued, file.id) or MapSet.member?(state.failed, version(file)) do
      {:noreply, state}
    else
      state = %{
        state
        | queue: :queue.in(file, state.queue),
          queued: MapSet.put(state.queued, file.id)
      }

      {:noreply, next(state)}
    end
  end

  @impl true
  def handle_info({ref, result}, %{running: {ref, file}} = state) do
    Process.demonitor(ref, [:flush])

    state =
      case result do
        :ok ->
          state

        {:error, {_kind, message}} ->
          Logger.warning("Chapter pictures for #{file.path} failed: #{message}")
          %{state | failed: MapSet.put(state.failed, version(file))}
      end

    {:noreply, next(done(state, file))}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, %{running: {ref, file}} = state) do
    Logger.error("Chapter pictures for #{file.path} crashed: #{inspect(reason)}")
    state = %{state | failed: MapSet.put(state.failed, version(file))}
    {:noreply, next(done(state, file))}
  end

  defp done(state, file),
    do: %{state | running: nil, queued: MapSet.delete(state.queued, file.id)}

  defp next(%{running: nil} = state) do
    case :queue.out(state.queue) do
      {{:value, file}, queue} ->
        task =
          Task.Supervisor.async_nolink(Thalia.ChapterImages.Tasks, fn ->
            ChapterImages.generate(file)
          end)

        %{state | queue: queue, running: {task.ref, file}}

      {:empty, _queue} ->
        state
    end
  end

  defp next(state), do: state

  defp version(file), do: {file.id, file.size_bytes, file.mtime}
end
