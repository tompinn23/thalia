defmodule Thalia.Preferences do
  @moduledoc """
  Each user's playback preferences: which audio and subtitle languages they
  want, and when subtitles should show.

  > #### Stubs {: .warning}
  >
  > `get_playback/1` returns the defaults; `save_playback/2` returns
  > `{:error, :not_implemented}`.

  A natural first thing to implement: an embedded schema or a small
  `user_preferences` table, then real `get_playback/1` and `save_playback/2`.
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

  @typedoc "Languages are ISO 639-2 codes, most wanted first."
  @type playback :: %{
          audio_languages: [String.t()],
          subtitle_languages: [String.t()],
          subtitle_mode: String.t()
        }

  @spec get_playback(Scope.t()) :: playback()
  def get_playback(%Scope{} = _scope) do
    Stub.reply(%{audio_languages: [], subtitle_languages: [], subtitle_mode: "foreign"})
  end

  @spec save_playback(Scope.t(), map()) :: {:ok, playback()} | {:error, term()}
  def save_playback(%Scope{} = _scope, _attrs), do: Stub.not_implemented()
end
