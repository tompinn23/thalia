defmodule Thalia.Scanner.Names do
  @braced_id ~r"\{(imdb|tmdb|tvdb)-([^}]+)\}"i
  @bracketed_id ~r"\[(imdb|tmdb|tvdb)id-([^]]+)\]"i

  @trailing_year ~r/^(.*?)[\s_]*\((\d{4})\)\s*$/

  @season_folder ~r/(?i)^(?:season|series|staffel|saison|temporada)[\s._-]*(\d{1,4})$|^s(\d{1,4})$/
  @specials_folder ~r/(?i)^specials?$/

  @sxxeyy ~r/(?i)(?<![a-z0-9])s(\d{1,4})[\s._-]*e(\d{1,4})((?:[\s._-]*-?[\s._-]*e\d{1,4}|-\d{1,4}(?![\dp]))*)/
  @nxnn ~r/(?i)(?<![a-z0-9])s?(\d{1,2})x(\d{2,3})((?:[-_]x?\d{2,3}(?![\dp]))*)(?![\dp])/
  @extra_number ~r/(?i)(-)?\s*[._ ]*e?(\d{1,4})/

  # Where release info starts in a name: "[Bluray-1080p]", "-WEBRip-1080p", ".720p", ...
  # Words that also occur in titles (WEB, DVD, UHD, PROPER) only count in upper case,
  # so only the first group is case-insensitive.
  @quality ~r/
    \s*\[
    | [\s._-]+
      (?=
        (?:
          (?i:bluray|blu-ray|bdrip|brrip|bdremux|web-?dl|webrip|hdtv|pdtv|sdtv|dvdrip|remux|hdrip
             |\d{3,4}p|x26[45]|h\.?26[45]|hevc|xvid)
          | WEB|DVD|UHD|PROPER|REPACK
        )
        (?![A-Za-z])
      )
  /x

  # Scene-style year: the last year-like number, so Blade.Runner.2049.2017 is 2017.
  @scene_year ~r/^(.+)[\s._(]+((?:19|20)\d{2})(?:[\s._)\]]|$)/
  @sample ~r/(?i)(?:^|[\s._-])sample(?:[\s._-]|$)/

  @leading_separators ~r/^[\s._-]+/
  @trailing_separators ~r/[\s._-]+$/
  # Outside scene names a trailing dot belongs to the title ("The Venture Bros.").
  @trailing_separators_keep_dot ~r/[\s_-]+$/
  @repeated_spaces ~r/\s{2,}/

  # Folders holding bonus material rather than episodes or the main feature.
  @extras_dirs MapSet.new([
                 "extras",
                 "featurettes",
                 "behind the scenes",
                 "deleted scenes",
                 "interviews",
                 "scenes",
                 "shorts",
                 "trailers",
                 "other",
                 "others",
                 "samples",
                 "sample",
                 "bonus",
                 "making of"
               ])

  def parse_name(name) do
    scene = scene?(name)

    {rest, ids} =
      {name, %{}}
      |> collect_ids(@braced_id)
      |> collect_ids(@bracketed_id)

    rest = cut_quality(rest)

    {rest, year} =
      case Regex.run(@trailing_year, rest, capture: :all_but_first) do
        [title, year] ->
          {title, String.to_integer(year)}

        nil ->
          case Regex.run(@scene_year, rest, capture: :all_but_first) do
            [title, year] ->
              if String.trim(title) == "", do: {rest, nil}, else: {title, String.to_integer(year)}

            nil ->
              {rest, nil}
          end
      end

    %{name: clean(rest, scene), year: year, ids: ids}
  end

  @doc "`Season 01` -> 1, `S02` -> 2, `Specials` -> 0, anything else nil."
  @spec parse_season_folder(String.t()) :: non_neg_integer() | nil
  def parse_season_folder(folder) do
    name = String.trim(folder)

    if Regex.match?(@specials_folder, name) do
      0
    else
      case Regex.run(@season_folder, name, capture: :all_but_first) do
        # "Season 1": the first alternative matched.
        [season] -> String.to_integer(season)
        # "S02": the second did; the first group comes back as "".
        ["", season] -> String.to_integer(season)
        nil -> nil
      end
    end
  end

  @doc """
  Episode numbering in a file name without extension: `S01E02`, `S01E02-E03`, `1x02`, ...
  `before` is the text ahead of the marker, usually the show; `title` is nil when there is none.
  """
  @spec parse_episode(String.t()) ::
          %{
            season: non_neg_integer(),
            episodes: [non_neg_integer()],
            title: String.t() | nil,
            before: String.t()
          }
          | nil
  def parse_episode(name) do
    Enum.find_value([@sxxeyy, @nxnn], fn regex ->
      case Regex.run(regex, name, return: :index) do
        nil ->
          nil

        [{whole_start, whole_len}, season, {first_start, first_len} = first, more] ->
          first_num = String.to_integer(extract(name, first))

          # "s04x04-404 Not Found": the number belongs to the title, not a range to 404.
          {episodes, title_start} =
            case episodes(first_num, extract(name, more)) do
              nil -> {[first_num], first_start + first_len}
              list -> {list, whole_start + whole_len}
            end

          rest = binary_part(name, title_start, byte_size(name) - title_start)

          %{
            season: String.to_integer(extract(name, season)),
            episodes: episodes,
            title: episode_title(rest, scene?(name)),
            before: binary_part(name, 0, whole_start)
          }
      end
    end)
  end

  @spec extras_dir?(String.t()) :: boolean()
  def extras_dir?(folder) do
    String.downcase(String.trim(folder)) in @extras_dirs
  end

  @spec sample?(String.t()) :: boolean()
  def sample?(file_name), do: Regex.match?(@sample, file_name)

  defp extract(name, {start, len}), do: binary_part(name, start, len)

  @doc """
  The episodes of a multi-episode marker, from the first number and the text after it.
  One dashed number is a range (E01-E03, E01-03), anything else a list (E01E02E03). Each
  must follow the one before by 1 to 50, or they aren't episode numbers and this returns nil.
  """
  @spec episodes(non_neg_integer(), String.t()) :: [non_neg_integer()] | nil
  def episodes(first, more) do
    extra =
      Regex.scan(@extra_number, more, capture: :all_but_first)
      |> Enum.map(fn [dash, number] -> {dash == "-", String.to_integer(number)} end)

    numbers = [first | Enum.map(extra, fn {_dashed, number} -> number end)]

    if increasing?(numbers) do
      case extra do
        [{true, last}] -> Enum.to_list(first..last)
        _list -> numbers
      end
    end
  end

  defp increasing?(numbers) do
    numbers
    |> Enum.chunk_every(2, 1, :discard)
    |> Enum.all?(fn [previous, next] -> next > previous and next - previous <= 50 end)
  end

  # Text after the episode marker up to the release info; may be nothing ("S01E01.720p...").
  defp episode_title(rest, scene) do
    rest =
      case Regex.run(@quality, rest, return: :index) do
        [{start, _length}] -> binary_part(rest, 0, start)
        nil -> rest
      end

    case clean(rest, scene) do
      "" -> nil
      title -> title
    end
  end

  defp collect_ids({name, ids}, regex) do
    ids =
      Regex.scan(regex, name, capture: :all_but_first)
      |> Enum.reduce(ids, fn [kind, value], acc ->
        Map.put_new(acc, String.downcase(kind), String.trim(value))
      end)

    {Regex.replace(regex, name, " "), ids}
  end

  defp scene?(name) do
    name = String.trim(name)
    !String.contains?(name, " ") && String.contains?(name, [".", "_"])
  end

  defp cut_quality(name) do
    case Regex.run(@quality, name, return: :index) do
      [{start, _length}] when start > 0 -> binary_part(name, 0, start)
      _no_match -> name
    end
  end

  defp clean(name, scene) do
    name
    |> String.trim()
    |> despace(scene)
    |> String.replace(@leading_separators, "")
    |> String.replace(@repeated_spaces, " ")
    |> String.trim()
  end

  # Scene names use dots and underscores for spaces, so a trailing dot is a separator.
  defp despace(name, true) do
    name
    |> String.replace([".", "_"], " ")
    |> String.replace(@trailing_separators, "")
  end

  # Elsewhere a trailing dot belongs to the title ("The Venture Bros.").
  defp despace(name, false) do
    String.replace(name, @trailing_separators_keep_dot, "")
  end
end
