defmodule Thalia.Subtitles.Jobs do
  @moduledoc """
  Runs subtitle work (`Thalia.Subtitles`) one job per cache directory at a time. A caller
  asking for a directory already being worked on waits for that job's result instead of
  starting another, which would run ffmpeg twice to write the same files.

  Jobs run in `Thalia.Subtitles.Tasks`, not in this process, so a slow extraction holds up only
  the callers waiting for it.
  """
  use GenServer

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc """
  Runs `job` for `key`, or waits for the job already running for it, and returns its result.
  A job that crashes is `{:error, {:failed, reason}}` for everyone waiting.
  """
  @spec run(String.t(), (-> result), timeout()) :: result when result: term()
  def run(key, job, timeout), do: GenServer.call(__MODULE__, {:run, key, job}, timeout)

  @impl true
  def init(:ok), do: {:ok, %{}}

  # jobs: key => {task ref, callers waiting}
  @impl true
  def handle_call({:run, key, job}, from, jobs) do
    case jobs do
      %{^key => {ref, waiting}} ->
        {:noreply, Map.put(jobs, key, {ref, [from | waiting]})}

      _none ->
        task = Task.Supervisor.async_nolink(Thalia.Subtitles.Tasks, job)
        {:noreply, Map.put(jobs, key, {task.ref, [from]})}
    end
  end

  @impl true
  def handle_info({ref, result}, jobs) when is_reference(ref) do
    Process.demonitor(ref, [:flush])
    {:noreply, finish(jobs, ref, result)}
  end

  def handle_info({:DOWN, ref, :process, _pid, reason}, jobs),
    do: {:noreply, finish(jobs, ref, {:error, {:failed, Exception.format_exit(reason)}})}

  defp finish(jobs, ref, result) do
    {key, {^ref, waiting}} = Enum.find(jobs, fn {_key, {job_ref, _waiting}} -> job_ref == ref end)
    for from <- waiting, do: GenServer.reply(from, result)
    Map.delete(jobs, key)
  end
end
