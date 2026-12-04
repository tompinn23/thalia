defmodule Thalia.Logs do
  @moduledoc """
  The server's log, kept for the admin Logs page: every event at info or above goes to
  `<data_dir>/logs/thalia.log` as well as wherever the console log goes. That file is written
  by OTP's own file handler (`logger_std_h`), which rotates it at 10 MB and keeps 5 old ones
  (`thalia.log.0`, the newest, to `thalia.log.4`), so it lasts across restarts.

  Each event starts a line as `2026-12-04 02:00:00.123 [info] message`, in the server's local
  time; a message's further lines follow as they are.
  """

  @handler :thalia_file
  @max_bytes 10_000_000
  @max_files 5
  # How much of the end of the log `recent/2` reads: thousands of events.
  @tail_bytes 1_000_000

  @type event :: %{at: NaiveDateTime.t(), level: Logger.level(), message: String.t()}

  @doc "Starts writing the log file. For the application's start."
  @spec attach() :: :ok
  def attach do
    file = path()
    File.mkdir_p!(Path.dirname(file))

    config = %{
      level: :info,
      config: %{
        file: String.to_charlist(file),
        max_no_bytes: @max_bytes,
        max_no_files: @max_files
      },
      formatter:
        Logger.Formatter.new(format: "$date $time [$level] $message\n", colors: [enabled: false])
    }

    case :logger.add_handler(@handler, :logger_std_h, config) do
      :ok ->
        :ok

      {:error, {:already_exist, @handler}} ->
        :ok

      {:error, reason} ->
        raise "starting the log file #{file} failed: #{inspect(reason)}"
    end
  end

  @doc "Writes out what's been logged so far: for tests, which read it straight after."
  @spec sync() :: :ok
  def sync, do: :logger_std_h.filesync(@handler)

  @doc """
  The newest `limit` events at `level` or above (`:info`, `:warning` or `:error`), newest
  first, from the end of the log file and, when that's too short, the last one rotated out.
  """
  @spec recent(Logger.level(), pos_integer()) :: [event()]
  def recent(level, limit) do
    current = path()

    events =
      case parse(tail(current)) do
        events when length(events) < limit -> parse(tail(current <> ".0")) ++ events
        events -> events
      end

    events
    |> Enum.filter(&(Logger.compare_levels(&1.level, level) != :lt))
    |> Enum.take(-limit)
    |> Enum.reverse()
  end

  defp path, do: Path.join([Application.fetch_env!(:thalia, :data_dir), "logs", "thalia.log"])

  # The last @tail_bytes of the file, from the first whole line; "" when there's no file.
  defp tail(file) do
    case File.open(file, [:read, :binary]) do
      {:ok, io} ->
        try do
          {:ok, size} = :file.position(io, :eof)
          from = max(size - @tail_bytes, 0)

          text =
            case :file.pread(io, from, size - from) do
              {:ok, text} -> text
              :eof -> ""
            end

          if from == 0, do: text, else: text |> String.split("\n", parts: 2) |> Enum.at(1, "")
        after
          File.close(io)
        end

      {:error, :enoent} ->
        ""
    end
  end

  @start ~r/\A(\d{4}-\d\d-\d\d) (\d\d:\d\d:\d\d\.\d{3}) \[(\w+)\] (.*)\z/

  # Oldest first. Lines before the first event's (the tail cut into its message) are dropped.
  defp parse(text) do
    text
    |> String.split("\n")
    |> Enum.reduce([], fn line, events ->
      case Regex.run(@start, line) do
        [_, date, time, level, message] ->
          at = NaiveDateTime.from_iso8601!("#{date} #{time}")
          [%{at: at, level: level(level), message: message} | events]

        nil ->
          case events do
            [event | rest] when line != "" ->
              [%{event | message: event.message <> "\n" <> line} | rest]

            _ ->
              events
          end
      end
    end)
    |> Enum.reverse()
  end

  @levels Map.new(~w(emergency alert critical error warning notice info debug)a, &{"#{&1}", &1})

  defp level(text), do: Map.fetch!(@levels, text)
end
