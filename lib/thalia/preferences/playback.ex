defmodule Thalia.Preferences.Playback do
  @moduledoc """
  One user's playback preferences, a row of `user_preferences`. See `Thalia.Preferences`.
  """

  use Ecto.Schema
  import Ecto.Changeset

  alias Thalia.Scanner.Languages

  @type t :: %__MODULE__{
          user_id: integer(),
          audio_languages: [String.t()],
          subtitle_languages: [String.t()],
          subtitle_mode: String.t()
        }

  @max_languages 8
  @modes ~w(off forced foreign always)

  @primary_key {:user_id, :id, autogenerate: false}
  schema "user_preferences" do
    field :audio_languages, {:array, :string}, default: []
    field :subtitle_languages, {:array, :string}, default: []
    field :subtitle_mode, :string, default: "off"
  end

  @doc """
  Validates the languages (at most #{@max_languages} each, three-letter ISO 639 codes,
  lowercased, duplicates dropped) and the subtitle mode.
  """
  @spec changeset(t(), map()) :: Ecto.Changeset.t()
  def changeset(prefs, attrs) do
    prefs
    |> cast(attrs, [:audio_languages, :subtitle_languages, :subtitle_mode])
    |> validate_required([:subtitle_mode])
    |> validate_inclusion(:subtitle_mode, @modes)
    |> languages(:audio_languages)
    |> languages(:subtitle_languages)
  end

  @spec languages(Ecto.Changeset.t(), atom()) :: Ecto.Changeset.t()
  defp languages(changeset, field) do
    changeset
    |> update_change(field, fn codes ->
      codes |> Enum.map(&three_letters/1) |> Enum.uniq()
    end)
    |> validate_length(field, max: @max_languages)
    |> validate_change(field, fn field, codes ->
      case Enum.reject(codes, &Regex.match?(~r/^[a-z]{3}$/, &1)) do
        [] -> []
        bad -> [{field, "#{Enum.join(bad, ", ")}: use language codes, like en or eng"}]
      end
    end)
  end

  # en and eng are eng; a code that isn't a language is kept as typed, for the error to name.
  defp three_letters(code) do
    code = code |> String.trim() |> String.downcase()
    Languages.code(code) || code
  end
end
