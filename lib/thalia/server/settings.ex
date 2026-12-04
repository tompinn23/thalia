defmodule Thalia.Server.Settings do
  @moduledoc """
  The server settings admins can change (the API's `SettingEntry`), over thalia's own config.

  Each setting stands for one key of `config :thalia`, whose value in `config/*.exs` is its
  default. An admin's change is saved in the database (`Thalia.Server.SavedSetting`) and put
  over the config when the server starts (`apply_saved/0`, before anything reads it). A
  setting that's read as it's used takes effect at once too; one that's read when something
  starts says `restart: true`, and `pending_restart` until the server restarts.

  A setting named in `config :thalia, :locked_settings` (runtime.exs puts discovery there on
  Windows, which mDNS can't run on) shows its config value and can't be changed.

  Only what thalia has a setting for is here: calliope's transcode limits, idle timeouts,
  probe threads, CORS origins and token lifetimes have nothing behind them yet. The one
  `:origins` setting is `server.endpoints`, the addresses `Thalia.Server.endpoints/0` lists.
  """

  import Ecto.Query, only: [from: 2]

  require Logger

  alias Thalia.Repo
  alias Thalia.Server.{SavedSetting, Setting}

  @definitions [
    %{
      key: "server.name",
      group: :server,
      label: "Server name",
      help: "Shown to apps looking for servers and signing in",
      type: :string,
      path: {:server, :name},
      fallback: "calliope",
      restart: false
    },
    %{
      key: "server.endpoints",
      group: :server,
      label: "Addresses apps can use",
      help: "Apps try each and use the fastest; when not set, every address this machine has",
      type: :origins,
      path: {:server, :endpoints},
      fallback: [],
      restart: false
    },
    %{
      key: "discovery.enabled",
      group: :server,
      label: "Announce on the local network",
      help: "Apps on this network find the server by themselves (mDNS)",
      type: :bool,
      path: {:discovery, :enabled},
      fallback: true,
      restart: true
    },
    %{
      key: "transcode.hardware",
      group: :playback,
      label: "Hardware acceleration",
      help: "Use NVENC, Quick Sync, AMF or VA-API where the server has them",
      type: :bool,
      path: {:transcode, :hardware},
      fallback: true,
      restart: true
    },
    %{
      key: "segments.enabled",
      group: :playback,
      label: "Detect intros and credits",
      help: "Nightly, in the detection window",
      type: :bool,
      path: {:segments, :enabled},
      fallback: true,
      restart: false
    },
    %{
      key: "segments.threads",
      group: :playback,
      label: "Intro detection threads",
      help: "Fingerprints ffmpeg makes at once",
      type: :int,
      min: 1,
      max: 32,
      path: {:segments, :threads},
      fallback: 4,
      restart: false
    },
    %{
      key: "trickplay.enabled",
      group: :thumbnails,
      label: "Make trickplay thumbnails",
      help: "Seek-bar previews",
      type: :bool,
      path: {:trickplay, :enabled},
      fallback: true,
      restart: true
    },
    %{
      key: "trickplay.width",
      group: :thumbnails,
      label: "Trickplay width (px)",
      help: "For files made from now on",
      type: :int,
      min: 64,
      max: 1920,
      path: {:trickplay, :width},
      fallback: 320,
      restart: false
    },
    %{
      key: "trickplay.interval-seconds",
      group: :thumbnails,
      label: "Trickplay interval (seconds)",
      help: "For files made from now on",
      type: :int,
      min: 1,
      max: 600,
      path: {:trickplay, :interval_seconds},
      fallback: 10,
      restart: false
    },
    %{
      key: "trickplay.columns",
      group: :thumbnails,
      label: "Trickplay sheet columns",
      help: "",
      type: :int,
      min: 1,
      max: 50,
      path: {:trickplay, :columns},
      fallback: 10,
      restart: false
    },
    %{
      key: "trickplay.rows",
      group: :thumbnails,
      label: "Trickplay sheet rows",
      help: "",
      type: :int,
      min: 1,
      max: 50,
      path: {:trickplay, :rows},
      fallback: 10,
      restart: false
    },
    %{
      key: "trickplay.keyframes-only",
      group: :thumbnails,
      label: "Trickplay keyframes only",
      help: "Much faster, but frames repeat where keyframes are far apart",
      type: :bool,
      path: {:trickplay, :keyframes_only},
      fallback: true,
      restart: false
    },
    %{
      key: "trickplay.max-concurrent",
      group: :thumbnails,
      label: "Trickplay workers",
      help: "Files made at once; half the cores, at most 4, when not set",
      type: :int,
      min: 1,
      max: 16,
      path: {:trickplay, :workers},
      fallback: nil,
      restart: true
    },
    %{
      key: "chapters.images",
      group: :thumbnails,
      label: "Make chapter pictures",
      help: "",
      type: :bool,
      path: {:chapter_images, :enabled},
      fallback: true,
      restart: false
    },
    %{
      key: "chapters.width",
      group: :thumbnails,
      label: "Chapter picture width (px)",
      help: "For files made from now on",
      type: :int,
      min: 64,
      max: 1920,
      path: {:chapter_images, :width},
      fallback: 320,
      restart: false
    },
    %{
      key: "ffmpeg.nice",
      group: :thumbnails,
      label: "ffmpeg priority",
      help: "Niceness of every ffmpeg run (thumbnails, intros, transcodes): 0 normal, 19 lowest",
      type: :int,
      min: 0,
      max: 19,
      path: {:ffmpeg_nice},
      fallback: 10,
      restart: false
    }
  ]

  @defaults_key {__MODULE__, :defaults}

  @doc """
  Puts admins' saved values over the config, remembering the config's own values first as the
  defaults. For the application's start, after the migrations: returns `:ignore`.
  """
  @spec apply_saved() :: :ignore
  def apply_saved do
    :persistent_term.put(@defaults_key, Map.new(@definitions, &{&1.key, running(&1)}))
    locked = locked()

    for %SavedSetting{key: key, value: value} <- Repo.all(SavedSetting) do
      case Enum.find(@definitions, &(&1.key == key)) do
        nil ->
          Logger.warning("Ignoring saved setting #{key}: thalia has no such setting any more")

        definition ->
          if key in locked do
            Logger.warning("Ignoring saved setting #{key}: it's locked by the config")
          else
            {:ok, parsed} = parse(definition, value)
            put(definition, parsed)
          end
      end
    end

    :ignore
  end

  @doc "Every setting in `groups`, as the server has it now."
  @spec list([Setting.group()]) :: [Setting.t()]
  def list(groups) do
    saved = Map.new(Repo.all(SavedSetting), &{&1.key, &1.value})
    for definition <- @definitions, definition.group in groups, do: setting(definition, saved)
  end

  @doc """
  Saves `key`'s value (a string, as the API sends it); nil goes back to the default. A setting
  read as it's used takes effect at once.
  """
  @spec save(String.t(), String.t() | nil) ::
          {:ok, Setting.t()} | {:error, :not_found | :locked | {:invalid, String.t()}}
  def save(key, value) do
    with %{} = definition <- Enum.find(@definitions, &(&1.key == key)) || {:error, :not_found},
         :ok <- if(key in locked(), do: {:error, :locked}, else: :ok),
         {:ok, parsed} <- if(value == nil, do: {:ok, nil}, else: parse(definition, value)) do
      if value == nil do
        Repo.delete_all(from_key(key))
      else
        Repo.insert!(%SavedSetting{key: key, value: format(parsed)},
          on_conflict: [set: [value: format(parsed), updated_at: DateTime.utc_now(:second)]],
          conflict_target: :key
        )
      end

      unless definition.restart,
        do: put(definition, if(value, do: parsed, else: default(definition)))

      saved = Map.new(Repo.all(SavedSetting), &{&1.key, &1.value})
      {:ok, setting(definition, saved)}
    end
  end

  defp from_key(key), do: from(s in SavedSetting, where: s.key == ^key)

  defp setting(definition, saved) do
    value = Map.get(saved, definition.key)
    locked? = definition.key in locked()
    default = default(definition)
    running = running(definition)

    %Setting{
      key: definition.key,
      group: definition.group,
      label: definition.label,
      help: definition.help,
      type: definition.type,
      default_value: text(default),
      restart: definition.restart,
      min: definition[:min],
      max: definition[:max],
      value: if(locked?, do: nil, else: value),
      source:
        cond do
          locked? -> :locked
          value -> :file
          true -> :default
        end,
      pending_restart:
        definition.restart and not locked? and
          (value || text(default)) != text(running)
    }
  end

  defp locked, do: Application.get_env(:thalia, :locked_settings, [])

  # The config's own value, as it was before saved values went over it.
  defp default(definition) do
    defaults = :persistent_term.get(@defaults_key, %{})
    Map.get_lazy(defaults, definition.key, fn -> running(definition) end)
  end

  # What the server is using now.
  defp running(%{path: {app_key}} = d), do: Application.get_env(:thalia, app_key, d.fallback)

  defp running(%{path: {app_key, sub_key}} = d),
    do: Keyword.get(Application.get_env(:thalia, app_key, []), sub_key, d.fallback)

  defp put(%{path: {app_key}}, value), do: Application.put_env(:thalia, app_key, value)

  defp put(%{path: {app_key, sub_key}}, nil) do
    Application.put_env(
      :thalia,
      app_key,
      Keyword.delete(Application.get_env(:thalia, app_key, []), sub_key)
    )
  end

  defp put(%{path: {app_key, sub_key}}, value) do
    Application.put_env(
      :thalia,
      app_key,
      Keyword.put(Application.get_env(:thalia, app_key, []), sub_key, value)
    )
  end

  defp parse(%{type: :string}, value) when is_binary(value) do
    case String.trim(value) do
      "" -> {:error, {:invalid, "can't be blank"}}
      trimmed -> {:ok, trimmed}
    end
  end

  defp parse(%{type: :bool}, value) when value in ["true", "false"], do: {:ok, value == "true"}
  defp parse(%{type: :bool}, _value), do: {:error, {:invalid, "must be true or false"}}

  defp parse(%{type: :int, min: min, max: max}, value) when is_binary(value) do
    case Integer.parse(String.trim(value)) do
      {n, ""} when n >= min and n <= max -> {:ok, n}
      _ -> {:error, {:invalid, "must be a whole number from #{min} to #{max}"}}
    end
  end

  defp parse(%{type: :origins}, value) when is_binary(value) do
    urls =
      for url <- String.split(value, ","),
          url = url |> String.trim() |> String.trim_trailing("/"),
          url != "",
          uniq: true,
          do: url

    case Enum.reject(urls, &address?/1) do
      [] when urls == [] ->
        {:error, {:invalid, "can't be blank"}}

      [] ->
        {:ok, urls}

      bad ->
        {:error,
         {:invalid, "must be http:// or https:// addresses with no path: #{Enum.join(bad, ", ")}"}}
    end
  end

  defp parse(_definition, _value), do: {:error, {:invalid, "must be a string"}}

  # An address a client can be pointed at: scheme, host and maybe a port, nothing more.
  defp address?(url) do
    case URI.new(url) do
      {:ok, %URI{scheme: scheme, host: host, path: nil, query: nil, fragment: nil, userinfo: nil}}
      when scheme in ["http", "https"] and host not in [nil, ""] ->
        true

      _ ->
        false
    end
  end

  # As text, nil staying nil: `false` is a value here, so no `&&`.
  defp text(nil), do: nil
  defp text([]), do: nil
  defp text(value), do: format(value)

  defp format(value) when is_boolean(value), do: to_string(value)
  defp format(value) when is_integer(value), do: Integer.to_string(value)
  defp format(value) when is_binary(value), do: value
  defp format(value) when is_list(value), do: Enum.join(value, ",")
end
