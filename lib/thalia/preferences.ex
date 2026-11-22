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

  > #### Stubs {: .warning}
  >
  > `get_playback/1` returns the defaults; `save_playback/2` returns
  > `{:error, :not_implemented}`.

  A natural first thing to implement: an embedded schema or a small
  `user_preferences` table.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @subtitle_modes [
    {"Never", "off"},
    {"Only for foreign-language parts", "forced"},
    {"When I'm not hearing one of my languages", "foreign"},
    {"Always", "always"}
  ]

  @languages ~w(eng jpn fra deu spa ita por kor zho rus nld swe nor dan fin pol tur ara heb hin)

  def subtitle_modes, do: @subtitle_modes
  def languages, do: @languages

  @type playback :: %{
          audio_languages: [String.t()],
          subtitle_languages: [String.t()],
          subtitle_mode: String.t()
        }

  @spec get_playback(Scope.t()) :: playback()
  def get_playback(%Scope{} = _scope) do
    Stub.reply(%{audio_languages: [], subtitle_languages: [], subtitle_mode: "off"})
  end

  @spec save_playback(Scope.t(), map()) ::
          {:ok, playback()} | {:error, :not_implemented | Ecto.Changeset.t()}
  def save_playback(%Scope{} = _scope, _attrs), do: Stub.not_implemented()
end
