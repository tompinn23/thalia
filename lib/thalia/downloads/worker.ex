defmodule Thalia.Downloads.Worker do
  @moduledoc """
  Makes one download, start to finish, in the calling process: prepares the run
  (`Thalia.Downloads.Encoder`), runs ffmpeg into the download's working directory, then moves
  the file into `<data_dir>/downloads` and marks it ready, or marks it failed. Progress is
  recorded once a percent. `Thalia.Downloads.Queue` calls it in a task of its own, so
  cancelling kills the task, and ffmpeg stops the next time it writes its progress.
  """

  require Logger

  alias Thalia.{Downloads, Media, Preferences, Repo}
  alias Thalia.Accounts.{Scope, User}
  alias Thalia.Downloads.{Download, Encoder}

  # The most of ffmpeg's error kept on a failed download.
  @error_length 2000
  # Progress is saved and broadcast at most this often, in ms.
  @progress_every 1000

  @doc "Makes the queued download `id`. Returns its new state, or nil when it's gone."
  @spec make(String.t()) :: Download.t() | nil
  def make(id) do
    case Repo.get(Download, id) do
      %Download{status: status} = download when status in [:queued, :running] ->
        download
        |> Downloads.update(
          status: :running,
          progress: 0.0,
          error: nil,
          started_at: DateTime.utc_now(:second)
        )
        |> make_it()

      other ->
        other
    end
  end

  defp make_it(download) do
    work_dir = Downloads.work_dir(download.id)
    File.rm_rf!(work_dir)
    File.mkdir_p!(work_dir)
    started = System.monotonic_time(:millisecond)

    result =
      with {:ok, info, prefs} <- watch_info(download),
           {:ok, job} <- Encoder.prepare(download, info, prefs, work_dir) do
        Logger.info("Download #{short(download)} of item #{download.item_id}: #{job.describe}")
        Logger.debug(fn -> "Download #{short(download)}: ffmpeg #{Enum.join(job.args, " ")}" end)

        with :ok <- Encoder.run(job, progress_reporter(download)),
             do: finish(download, info.item, job)
      end

    took = div(System.monotonic_time(:millisecond) - started, 1000)

    case result do
      {:ok, ready} ->
        Logger.info("Download #{short(download)} ready in #{took} s: #{ready.size_bytes} bytes")
        ready

      {:error, message} ->
        Logger.warning("Download #{short(download)} failed after #{took} s: #{message}")
        File.rm_rf(work_dir)

        Downloads.update(download,
          status: :failed,
          error: String.slice(message, -@error_length, @error_length),
          finished_at: DateTime.utc_now(:second)
        )
    end
  end

  defp watch_info(download) do
    with %User{} = user <- Repo.get(User, download.user_id) || {:error, "The user is gone"},
         scope = Scope.for_user(user),
         %{} = info <-
           Media.get_watch_info(scope, download.item_id) || {:error, "The item is gone"} do
      {:ok, info, Preferences.get_playback(scope)}
    end
  end

  # Saves progress at most once a second.
  defp progress_reporter(download) do
    last = :counters.new(1, [])

    fn fraction ->
      now = System.monotonic_time(:millisecond)

      if now - :counters.get(last, 1) >= @progress_every do
        :counters.put(last, 1, now)
        Downloads.update(download, progress: Float.round(fraction, 3))
      end
    end
  end

  defp finish(download, item, job) do
    path = Path.join(Downloads.dir(), download.id <> Download.extension(item.type))

    with :ok <- rename(job.output, path),
         {:ok, %File.Stat{size: size}} <- File.stat(path) do
      File.rm_rf(Downloads.work_dir(download.id))

      {:ok,
       Downloads.update(download,
         status: :ready,
         progress: 1.0,
         path: path,
         size_bytes: size,
         duration_ms: job.duration_ms,
         finished_at: DateTime.utc_now(:second)
       )}
    else
      {:error, reason} -> {:error, "Could not keep the file: #{:file.format_error(reason)}"}
    end
  end

  defp rename(from, to) do
    case File.rename(from, to) do
      :ok -> :ok
      {:error, :exdev} -> with {:ok, _bytes} <- File.copy(from, to), do: File.rm(from)
      error -> error
    end
  end

  defp short(%Download{id: id}), do: String.slice(id, 0, 8)
end
