defmodule Thalia.Playback.TrackPicker do
  @moduledoc """
  Chooses a file's audio and subtitle tracks for a user who hasn't picked any,
  from their `Thalia.Preferences`. Languages match whatever way they're written
  (`en`, `eng`, `fre`, `fra`), via `Thalia.Scanner.Languages`.
  """

  alias Thalia.Media.MediaStream
  alias Thalia.Playback.Decider
  alias Thalia.Preferences
  alias Thalia.Scanner.Languages

  @doc """
  The audio track in the most wanted language the file has; nil when none
  matches (the caller then plays the file's default).
  """
  @spec audio([MediaStream.t()], Preferences.playback()) :: MediaStream.t() | nil
  def audio(streams, prefs),
    do: streams |> of_type(:audio) |> in_first_language(prefs.audio_languages, &preferred/1)

  @doc """
  The subtitle track the user's `subtitle_mode` asks for, given the audio that
  will play (nil when there's none); nil for no subtitle.
  """
  @spec subtitle([MediaStream.t()], MediaStream.t() | nil, Preferences.playback()) ::
          MediaStream.t() | nil
  def subtitle(streams, audio, prefs) do
    case {of_type(streams, :subtitle), mode(prefs.subtitle_mode, audio, prefs)} do
      {[], _mode} -> nil
      {_subtitles, :off} -> nil
      {subtitles, :forced} -> forced(subtitles, audio, prefs)
      {subtitles, :always} -> full(subtitles, prefs)
    end
  end

  @doc "The file's default track among `tracks`, else the first; nil for none."
  @spec default_or_first([MediaStream.t()]) :: MediaStream.t() | nil
  def default_or_first(tracks), do: Enum.find(tracks, & &1.default) || List.first(tracks)

  # "foreign" is a full track when the audio isn't in one of the user's languages, else forced.
  defp mode("off", _audio, _prefs), do: :off
  defp mode("forced", _audio, _prefs), do: :forced
  defp mode("always", _audio, _prefs), do: :always

  defp mode("foreign", audio, prefs),
    do: if(understands?(audio, prefs), do: :forced, else: :always)

  # The audio is in a language the user listed, or its language isn't known.
  defp understands?(nil, _prefs), do: true

  defp understands?(%MediaStream{language: language}, prefs) do
    known_language(language) == nil or
      Enum.any?(
        prefs.audio_languages ++ prefs.subtitle_languages,
        &same_language?(language, &1)
      )
  end

  # Forced tracks in the audio's language, else in the most wanted subtitle language.
  defp forced(subtitles, audio, prefs) do
    forced = Enum.filter(subtitles, & &1.forced)
    audio_languages = if audio, do: [audio.language], else: []
    in_first_language(forced, audio_languages ++ prefs.subtitle_languages, &text_first/1)
  end

  # A complete (not forced) track in the most wanted language that has one.
  defp full(subtitles, prefs) do
    subtitles
    |> Enum.reject(& &1.forced)
    |> in_first_language(prefs.subtitle_languages, &text_first/1)
  end

  defp in_first_language(tracks, languages, choose) do
    Enum.find_value(languages, fn language ->
      case Enum.filter(tracks, &same_language?(&1.language, language)) do
        [] -> nil
        matches -> choose.(matches)
      end
    end)
  end

  # Text before pictures (pictures are burned into the video), then the default, then the first.
  defp text_first(tracks) do
    case Enum.filter(tracks, &Decider.text_subtitle?(&1.codec)) do
      [] -> default_or_first(tracks)
      text -> default_or_first(text)
    end
  end

  # Not commentary when there is another, then the default, then the first.
  defp preferred(tracks) do
    case Enum.reject(tracks, &commentary?/1) do
      [] -> default_or_first(tracks)
      main -> default_or_first(main)
    end
  end

  defp commentary?(%MediaStream{title: nil}), do: false

  defp commentary?(%MediaStream{title: title}) do
    title = String.downcase(title)
    String.contains?(title, "commentary") or String.contains?(title, "description")
  end

  defp same_language?(a, b) do
    code = known_language(a)
    code != nil and code == known_language(b)
  end

  defp known_language(nil), do: nil
  defp known_language(language), do: Languages.code(language)

  defp of_type(streams, type), do: Enum.filter(streams, &(&1.type == type))
end
