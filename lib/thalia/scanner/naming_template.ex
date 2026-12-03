defmodule Thalia.Scanner.NamingTemplate do
  @moduledoc """
  A Sonarr/Radarr naming template compiled into a regex, so files named by those tools can be
  read back exactly.

  Syntax, as in Sonarr/Radarr:

    * `{Token Name}` or `{Token Name:00}` - a token, optionally with a format.
    * `{[MediaInfo VideoCodec]}`, `{-Release Group}` - characters before/after the name inside
      the braces are a prefix/suffix that is left out together with an empty value.
    * `{imdb-{ImdbId}}`, `[imdbid-{ImdbId}]` - the id idioms; outer braces are literal.

  Titles, years, ids, season, episode and episode title are captured. Tokens that only describe
  the release (quality, media info, release group, edition, custom formats, ...) match anything
  and are optional. Whitespace in the template matches any amount of whitespace.
  """

  alias Thalia.Scanner.Names

  @type field :: :title | :year | :imdb | :tmdb | :tvdb | :season | :episode | :episode_title

  @type t :: %__MODULE__{source: String.t(), regex: Regex.t(), fields: MapSet.t(field())}

  @typedoc "What a name matched by the template contains; fields the template lacks are nil."
  @type match :: %{
          title: String.t() | nil,
          year: non_neg_integer() | nil,
          ids: %{optional(String.t()) => String.t()},
          season: non_neg_integer() | nil,
          episodes: [non_neg_integer()] | nil,
          episode_title: String.t() | nil
        }

  @enforce_keys [:source, :regex, :fields]
  defstruct [:source, :regex, :fields]

  # Token names (lower case, no spaces/dots/underscores) and what they capture.
  @tokens %{
    "seriestitle" => [:title],
    "seriestitlethe" => [:title],
    "seriescleantitle" => [:title],
    "seriescleantitlethe" => [:title],
    "seriestitlewithoutyear" => [:title],
    "seriescleantitlewithoutyear" => [:title],
    "seriestitleyear" => [:title, :year],
    "seriescleantitleyear" => [:title, :year],
    "movietitle" => [:title],
    "movietitlethe" => [:title],
    "moviecleantitle" => [:title],
    "moviecleantitlethe" => [:title],
    "movieoriginaltitle" => [:title],
    "movietitleyear" => [:title, :year],
    "moviecleantitleyear" => [:title, :year],
    "year" => [:year],
    "seriesyear" => [:year],
    "releaseyear" => [:year],
    "movieyear" => [:year],
    "imdbid" => [:imdb],
    "tmdbid" => [:tmdb],
    "tvdbid" => [:tvdb],
    "season" => [:season],
    "episode" => [:episode],
    "episodetitle" => [:episode_title],
    "episodecleantitle" => [:episode_title]
  }

  @required [:title, :season, :episode]

  # {imdb-{ImdbId}} / {tmdb-{TmdbId}} / {tvdb-{TvdbId}}: literal braces around a token.
  @id_idiom ~r/^\{([A-Za-z]+-)\{([A-Za-z]+)\}\}/
  # Inside a token's braces: prefix, name, optional :format, suffix.
  @token ~r/^([^A-Za-z]*)([A-Za-z][A-Za-z0-9 ._]*?)(?::([^}]*))?([^A-Za-z0-9:]*)$/

  # Further episodes of a multi-episode file: -E03, E03, -03 (see Names.episodes/2).
  @more_episodes "(?<epmore>(?:\\s*-?\\s*E\\d{1,4}|-\\d{1,4}(?![\\dp]))*)"

  @spec compile(String.t()) :: {:ok, t()} | {:error, String.t()}
  def compile(template) do
    with {:ok, body, fields} <- build(template, template, 0, [], MapSet.new()) do
      case Regex.compile(IO.iodata_to_binary(["^", body, "$"]), "iu") do
        {:ok, regex} ->
          {:ok, %__MODULE__{source: template, regex: regex, fields: fields}}

        {:error, {reason, position}} ->
          {:error, "cannot compile '#{template}': #{reason} at position #{position}"}
      end
    end
  end

  @spec captures?(t(), field()) :: boolean()
  def captures?(%__MODULE__{fields: fields}, field), do: MapSet.member?(fields, field)

  @doc "Reads `name` with the template; nil when it does not match."
  @spec match(t(), String.t()) :: match() | nil
  def match(%__MODULE__{} = template, name) do
    with groups when groups != nil <- Regex.named_captures(template.regex, String.trim(name)),
         # Not a real range: let the fallback parser have it.
         {:ok, episodes} <- episodes(template, groups) do
      year = group(template, groups, :year)
      season = group(template, groups, :season)
      title = group(template, groups, :title)

      %{
        title: title && String.trim(title),
        year: year && String.to_integer(year),
        ids: ids(template, groups),
        season: season && String.to_integer(season),
        episodes: episodes,
        episode_title: episode_title(group(template, groups, :episode_title))
      }
    else
      _no_match -> nil
    end
  end

  defp ids(template, groups) do
    [:imdb, :tmdb, :tvdb]
    |> Enum.map(&{Atom.to_string(&1), group(template, groups, &1)})
    |> Enum.reject(fn {_id, value} -> is_nil(value) end)
    |> Map.new()
  end

  defp episodes(template, groups) do
    case group(template, groups, :episode) do
      nil ->
        {:ok, nil}

      first ->
        case Names.episodes(String.to_integer(first), groups["epmore"]) do
          nil -> :error
          episodes -> {:ok, episodes}
        end
    end
  end

  defp episode_title(nil), do: nil

  defp episode_title(title) do
    case String.trim(title) do
      "" -> nil
      trimmed -> trimmed
    end
  end

  # An optional group that took no part in the match comes back as "".
  defp group(template, groups, field) do
    if captures?(template, field) do
      case Map.fetch!(groups, Atom.to_string(field)) do
        "" -> nil
        value -> value
      end
    end
  end

  # Walks the template, collecting the regex source and the fields it captures.
  defp build(_template, "", _position, acc, fields), do: {:ok, acc, fields}

  defp build(template, "{" <> after_brace = rest, position, acc, fields) do
    case Regex.run(@id_idiom, rest) do
      [whole, prefix, name] ->
        {token, _required, fields} = token("", name, "", fields)
        acc = [acc, literal("{" <> prefix), token, literal("}")]
        build(template, drop(rest, whole), position + byte_size(whole), acc, fields)

      nil ->
        case :binary.match(after_brace, "}") do
          :nomatch ->
            {:error, "unclosed '{' at position #{position} in '#{template}'"}

          {close, 1} ->
            inner = binary_part(after_brace, 0, close)

            case Regex.run(@token, inner, capture: :all_but_first) do
              [prefix, name, _format, suffix] ->
                {token, required, fields} = token(prefix, name, suffix, fields)
                token = if required, do: token, else: ["(?:", token, ")?"]
                size = close + 2
                rest = binary_part(rest, size, byte_size(rest) - size)
                build(template, rest, position + size, [acc, token], fields)

              nil ->
                {:error, "cannot read token '{#{inner}}' in '#{template}'"}
            end
        end
    end
  end

  defp build(template, rest, position, acc, fields) do
    text =
      case :binary.match(rest, "{") do
        :nomatch -> rest
        {next, 1} -> binary_part(rest, 0, next)
      end

    build(template, drop(rest, text), position + byte_size(text), [acc, literal(text)], fields)
  end

  defp drop(rest, prefix),
    do: binary_part(rest, byte_size(prefix), byte_size(rest) - byte_size(prefix))

  # The regex for one token, whether it must be present, and the fields captured so far.
  defp token(prefix, name, suffix, fields) do
    key = name |> String.downcase() |> String.replace([" ", ".", "_"], "")

    {body, required, fields} =
      case Map.get(@tokens, key, []) do
        [:title, :year] ->
          {title, fields} = capture(fields, :title, ".+?")
          {year, fields} = capture(fields, :year, "\\d{4}")
          {[title, "\\s*\\(?", year, "\\)?"], true, fields}

        # Release info: quality, media info, release group, edition, ...
        [] ->
          {".*?", false, fields}

        [field] ->
          {body, fields} = capture(fields, field, pattern(field))
          {[body, more_episodes(field)], field in @required, fields}
      end

    {[literal(prefix), body, literal(suffix)], required, fields}
  end

  defp pattern(:title), do: ".+?"
  defp pattern(:year), do: "\\d{4}"
  defp pattern(:imdb), do: "tt\\d+"
  defp pattern(:tmdb), do: "\\d+"
  defp pattern(:tvdb), do: "\\d+"
  defp pattern(:season), do: "\\d{1,4}"
  defp pattern(:episode), do: "\\d{1,4}"
  defp pattern(:episode_title), do: ".*?"

  # An episode token also takes the further episodes of a multi-episode file.
  defp more_episodes(:episode), do: @more_episodes
  defp more_episodes(_field), do: ""

  # A named group the first time a field appears; a plain group for repeats (PCRE forbids
  # duplicate names).
  defp capture(fields, field, body) do
    if MapSet.member?(fields, field) do
      {["(?:", body, ")"], fields}
    else
      {["(?<", Atom.to_string(field), ">", body, ")"], MapSet.put(fields, field)}
    end
  end

  # Template text: whitespace runs match any whitespace, everything else literally.
  defp literal(text) do
    ~r/\s+|\S+/u
    |> Regex.scan(text)
    |> Enum.map(fn [part] ->
      if String.trim(part) == "", do: "\\s*", else: Regex.escape(part)
    end)
  end
end
