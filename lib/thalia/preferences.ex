defmodule Thalia.Preferences do
  @moduledoc """
  Each user's playback preferences (the API's `PlaybackPreferences`): which
  audio and subtitle languages they want, and when subtitles show.

    * `audio_languages`, `subtitle_languages` - most wanted first, at most 8,
      ISO 639 codes. The API accepts two letters (en) or three (eng) and
      saves three.
    * `subtitle_mode`:
      * `"off"` (the default) - never
      * `"forced"` - only forced tracks (foreign speech, signs) in the audio's language
      * `"foreign"` - a full track when the audio isn't in one of your languages, else as forced
      * `"always"` - a full track in the first subtitle language that has one

  Stored in `user_preferences` (see `Thalia.Preferences.Playback`). Codes are saved as
  three letters (ISO 639-2/B, as files tag their streams): `en` is saved as `eng`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Preferences.Playback
  alias Thalia.Repo

  @subtitle_modes [
    {"Never", "off"},
    {"Only for foreign-language parts", "forced"},
    {"When I'm not hearing one of my languages", "foreign"},
    {"Always", "always"}
  ]

  # As saved: ISO 639-2/B, what files tag their streams with.
  @languages ~w(eng jpn fre ger spa ita por kor chi rus dut swe nor dan fin pol tur ara heb hin)

  def subtitle_modes, do: @subtitle_modes
  def languages, do: @languages

  @type playback :: %{
          audio_languages: [String.t()],
          subtitle_languages: [String.t()],
          subtitle_mode: String.t()
        }

  @doc "The user's preferences; the defaults (no languages, subtitles off) until they save some."
  @spec get_playback(Scope.t()) :: playback()
  def get_playback(%Scope{} = scope), do: scope |> stored() |> to_playback()

  @doc "Replaces the user's preferences with `attrs` (string or atom keys)."
  @spec save_playback(Scope.t(), map()) :: {:ok, playback()} | {:error, Ecto.Changeset.t()}
  def save_playback(%Scope{} = scope, attrs) do
    scope
    |> stored()
    |> Playback.changeset(attrs)
    |> Repo.insert_or_update()
    |> case do
      {:ok, prefs} -> {:ok, to_playback(prefs)}
      error -> error
    end
  end

  @spec stored(Scope.t()) :: Playback.t()
  defp stored(scope),
    do: Repo.get(Playback, scope.user.id) || %Playback{user_id: scope.user.id}

  @spec to_playback(Playback.t()) :: playback()
  defp to_playback(prefs),
    do: Map.take(prefs, [:audio_languages, :subtitle_languages, :subtitle_mode])
end
