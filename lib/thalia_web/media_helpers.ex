defmodule ThaliaWeb.MediaHelpers do
  @moduledoc """
  Small pure functions the templates use to turn data into text and paths:
  "3 seasons · 24 episodes", "1h 52m", "S2 · E5", "3 days ago" ...

  Imported into every LiveView and component through `ThaliaWeb.html_helpers/0`.
  """

  alias Thalia.Media.{Item, MediaFile}

  ## Params

  @doc "A positive integer id from a URL param, or nil: `parse_id(\"12\")` is 12."
  def parse_id(param) when is_binary(param) do
    case Integer.parse(param) do
      {id, ""} when id > 0 -> id
      _ -> nil
    end
  end

  def parse_id(_param), do: nil

  ## Paths

  @doc "Where a card leads: the movie or show page, or the player for an episode."
  def item_path(%Item{type: :movie, id: id}), do: "/movies/#{id}"
  def item_path(%Item{type: :show, id: id}), do: "/shows/#{id}"
  def item_path(%Item{type: :season, parent_id: nil}), do: nil
  def item_path(%Item{type: :season, id: id, parent_id: show}), do: "/shows/#{show}?season=#{id}"
  def item_path(%Item{type: :episode, id: id}), do: "/watch/#{id}"
  def item_path(%Item{type: :audiobook, id: id}), do: "/books/#{id}"

  @doc "What a card's play button plays: the item itself, or a show's next episode."
  def play_path(%Item{type: type, id: id}) when type in [:movie, :episode], do: "/watch/#{id}"
  def play_path(%Item{type: :show, id: id}), do: "/play/#{id}"
  def play_path(%Item{type: :audiobook, id: id}), do: "/listen/#{id}"
  def play_path(%Item{}), do: nil

  @doc """
  Artwork URL (see `ThaliaWeb.ImageController`), to be scaled by the server to fit
  `width`; nil when the item has none of that kind.
  """
  def image_url(nil, _kind, _width), do: nil

  def image_url(%Item{} = item, kind, width) do
    if kind in item.images, do: "/media/items/#{item.id}/images/#{kind}?width=#{width}"
  end

  @doc """
  The headshot URL of the person at `index` in an item's people (see
  `ThaliaWeb.ImageController`), scaled to fit `width`; nil when they have none.
  """
  def person_image_url(%Item{id: id}, {%{image: image}, index}, width) when is_binary(image),
    do: "/media/items/#{id}/people/#{index}/image?width=#{width}"

  def person_image_url(%Item{}, {_person, _index}, _width), do: nil

  ## Text

  @rating_sources %{
    imdb: "IMDb",
    tmdb: "TMDB",
    trakt: "Trakt",
    metacritic: "Metacritic",
    rotten_tomatoes: "Rotten Tomatoes"
  }

  @doc ~S'A site and its score: `{"IMDb", "7.9"}`, `{"Rotten Tomatoes", "83%"}`.'
  def rating_label(%Thalia.Metadata.Rating{source: source, value: value}) do
    score =
      case source do
        :rotten_tomatoes -> "#{round(value)}%"
        :metacritic -> "#{round(value)}"
        _ten -> :erlang.float_to_binary(value / 1, decimals: 1)
      end

    {Map.fetch!(@rating_sources, source), score}
  end

  @doc ~S'"Continuing", "Ended" or "Upcoming" for a show; nil when unknown.'
  def status_label(nil), do: nil

  def status_label(status) when is_atom(status),
    do: status |> Atom.to_string() |> String.capitalize()

  @doc ~S"""
  A path as people expect to read it: a Windows drive letter in capitals ("e:/TV" to
  "E:/TV"). Paths are stored as `Path.expand/1` leaves them, which lowercases the letter.
  """
  def display_path(<<drive, ?:, rest::binary>>) when drive in ?a..?z,
    do: <<drive - 32, ?:, rest::binary>>

  def display_path(path) when is_binary(path), do: path

  @doc ~S'"2019 · 1h 52m" for a movie, "3 seasons · 24 episodes" for a show, "Ann Author · 9h 12m" for a book.'
  def item_subtitle(%Item{} = item) do
    parts =
      case item.type do
        :show ->
          [
            item.child_count > 0 && pluralize(item.child_count, "season"),
            (item.episode_count || 0) > 0 && pluralize(item.episode_count, "episode")
          ]

        :movie ->
          [
            item.year && to_string(item.year),
            item.duration_ms && format_duration(item.duration_ms)
          ]

        :audiobook ->
          [item.author, item.duration_ms && format_duration(item.duration_ms)]

        _ ->
          [item.year && to_string(item.year)]
      end

    parts |> Enum.filter(& &1) |> Enum.join(" · ")
  end

  @doc ~S'"1h 52m", "45m".'
  def format_duration(ms) when is_integer(ms) do
    minutes = round(ms / 60_000)
    hours = div(minutes, 60)
    if hours > 0, do: "#{hours}h #{rem(minutes, 60)}m", else: "#{minutes}m"
  end

  @doc ~S'"Book 2 of The Expanse", "The Expanse" without a position; nil outside a series.'
  def series_label(%Item{series: nil}), do: nil
  def series_label(%Item{series: series, series_position: nil}), do: series

  def series_label(%Item{series: series, series_position: position}) do
    number = if position == trunc(position), do: trunc(position), else: position
    "Book #{number} of #{series}"
  end

  @doc ~S'"1:02:03" or "2:03": a clock time for a position in ms.'
  def format_clock(ms) when is_integer(ms) do
    seconds = div(ms, 1000)
    {h, m, s} = {div(seconds, 3600), rem(div(seconds, 60), 60), rem(seconds, 60)}
    pad = &String.pad_leading(Integer.to_string(&1), 2, "0")
    if h > 0, do: "#{h}:#{pad.(m)}:#{pad.(s)}", else: "#{m}:#{pad.(s)}"
  end

  @doc "0.0..1.0 through a movie or episode, or nil when not part-way."
  def progress(%Item{watch: %{position_ms: pos}, duration_ms: dur})
      when is_integer(pos) and pos > 0 and is_integer(dur) and dur > 0,
      do: min(1.0, pos / dur)

  def progress(_item), do: nil

  @doc ~S'"42m left" for something part-way through, else nil.'
  def time_left(%Item{} = item) do
    if progress(item), do: "#{format_duration(item.duration_ms - item.watch.position_ms)} left"
  end

  @doc ~S'"S2 · E5", "Special 3", or "" when the numbers are unknown.'
  def episode_label(%Item{episode_number: nil}), do: ""
  def episode_label(%Item{season_number: 0, episode_number: e}), do: "Special #{e}"
  def episode_label(%Item{season_number: nil, episode_number: e}), do: "E#{e}"
  def episode_label(%Item{season_number: s, episode_number: e}), do: "S#{s} · E#{e}"

  @doc ~S'"Season 2", or "Specials" for season 0.'
  def season_label(%Item{season_number: 0}), do: "Specials"
  def season_label(%Item{season_number: nil, title: title}), do: title
  def season_label(%Item{season_number: n}), do: "Season #{n}"

  @doc "Up to two initials for an item without artwork: \"The Long Goodbye\" -> \"LG\"."
  def initials(title) do
    title
    |> String.replace(~r/^(the|a|an)\s+/i, "")
    |> String.split(~r/\s+/, trim: true)
    |> Enum.take(2)
    |> Enum.map_join(&String.upcase(String.first(&1)))
  end

  @doc ~S'"1 title", "3 titles".'
  def pluralize(1, word), do: "1 #{word}"
  def pluralize(n, word), do: "#{n} #{word}s"

  @doc ~S'"just now", "5 minutes ago", "in 2 hours", "3 days ago".'
  def ago(at, now \\ DateTime.utc_now())
  def ago(nil, _now), do: "–"

  def ago(%DateTime{} = at, now) do
    seconds = DateTime.diff(now, at)
    {amount, future?} = {abs(seconds), seconds < 0}

    text =
      cond do
        amount < 45 -> nil
        amount < 3600 -> pluralize(div(amount, 60) |> max(1), "minute")
        amount < 86_400 -> pluralize(div(amount, 3600), "hour")
        amount < 30 * 86_400 -> pluralize(div(amount, 86_400), "day")
        amount < 365 * 86_400 -> pluralize(div(amount, 30 * 86_400), "month")
        true -> pluralize(div(amount, 365 * 86_400), "year")
      end

    cond do
      text == nil -> "just now"
      future? -> "in #{text}"
      true -> "#{text} ago"
    end
  end

  @doc ~S'Decimal units, as a file manager writes them: "23.9 GB", "850 MB".'
  def file_size(bytes) when bytes >= 1_000_000_000,
    do: "#{:erlang.float_to_binary(bytes / 1_000_000_000, decimals: 1)} GB"

  def file_size(bytes) when bytes >= 1_000_000, do: "#{round(bytes / 1_000_000)} MB"
  def file_size(bytes), do: "#{max(1, round(bytes / 1000))} KB"

  @doc """
  The few facts about a file worth a badge: resolution, video codec, HDR,
  audio layout and size. `["1080p", "HEVC", "HDR10", "5.1", "23.9 GB"]`.
  """
  def file_badges(%MediaFile{} = file) do
    video = Enum.find(file.streams, &(&1.type == :video and not &1.attached_pic))
    audios = Enum.filter(file.streams, &(&1.type == :audio))
    audio = Enum.find(audios, & &1.default) || List.first(audios)

    [
      video && resolution(video.height),
      video && video.codec && String.upcase(video.codec),
      video && dynamic_range_label(video.dynamic_range),
      audio && audio.channel_layout,
      file_size(file.size_bytes)
    ]
    |> Enum.filter(& &1)
  end

  # SDR gets no badge.
  defp dynamic_range_label(nil), do: nil
  defp dynamic_range_label(:sdr), do: nil
  defp dynamic_range_label(:hdr10), do: "HDR10"
  defp dynamic_range_label(:hlg), do: "HLG"

  defp dynamic_range_label(dv)
       when dv in [:dolby_vision, :dolby_vision_hdr10, :dolby_vision_hlg, :dolby_vision_sdr],
       do: "Dolby Vision"

  defp resolution(nil), do: nil
  defp resolution(h) when h >= 2000, do: "4K"
  defp resolution(h) when h >= 1000, do: "1080p"
  defp resolution(h) when h >= 700, do: "720p"
  defp resolution(_), do: "SD"

  @scan_intervals [
    {"Only when I ask", ""},
    {"Every 15 minutes", "15"},
    {"Every hour", "60"},
    {"Every 6 hours", "360"},
    {"Every day", "1440"},
    {"Every week", "10080"}
  ]

  @doc "Choices for a library's timed scans, for a `<.input type=\"select\">`."
  def scan_interval_options, do: @scan_intervals

  @doc ~S'"every 6 hours", "every 90 minutes", "every day".'
  def interval_label(minutes) when rem(minutes, 10_080) == 0,
    do: if(minutes == 10_080, do: "every week", else: "every #{div(minutes, 10_080)} weeks")

  def interval_label(minutes) when rem(minutes, 1440) == 0,
    do: if(minutes == 1440, do: "every day", else: "every #{div(minutes, 1440)} days")

  def interval_label(minutes) when rem(minutes, 60) == 0,
    do: if(minutes == 60, do: "every hour", else: "every #{div(minutes, 60)} hours")

  def interval_label(minutes), do: "every #{minutes} minutes"

  @doc "What to tell the user when a context call fails."
  def error_message(:not_implemented), do: "That isn't implemented yet."
  def error_message(:not_found), do: "That doesn't exist (any more)."
  def error_message(:already_scanning), do: "It's being scanned already."
  def error_message(:already_refreshing), do: "Its metadata is being refreshed already."
  def error_message(:trickplay_disabled), do: "Trickplay is turned off on this server."
  def error_message({:unavailable, message}), do: message

  def error_message({kind, message}) when kind in [:open_failed, :no_stream_info, :read_failed],
    do: "The file couldn't be read: #{message}"

  def error_message(reason) when reason in [:probe_crashed, :probe_timeout],
    do: "The file couldn't be read (#{reason})."

  def error_message(:last_root), do: "A library keeps at least one folder."

  def error_message(:local_provider),
    do: "The local provider can't be removed. Switch it off instead."

  def error_message(:built_in), do: "Built-in apps can't be removed."
  def error_message(:forbidden), do: "You aren't allowed to do that."
  def error_message(:disabled), do: "This account is switched off."
  def error_message(:follows_tmdb), do: "This collection follows TMDB, so it can't be edited."
  def error_message(:wrong_item_type), do: "That kind of item can't go in this list."
  def error_message(:not_playable), do: "Shows and seasons aren't played themselves."

  def error_message(:last_admin),
    do: "The last working admin can't be removed, demoted or disabled."

  def error_message(:locked), do: "It's set in the server's config, so it can't be changed here."
  def error_message({:invalid, message}), do: "It #{message}."
  def error_message(:wrong_token), do: "That setup token is wrong."
  def error_message(:already_set_up), do: "This server is already set up."
  def error_message(:too_many_attempts), do: "Too many attempts. Wait a while and try again."

  def error_message(%Ecto.Changeset{} = changeset) do
    changeset
    |> Ecto.Changeset.traverse_errors(fn {message, opts} ->
      Enum.reduce(opts, message, fn {key, value}, acc ->
        String.replace(acc, "%{#{key}}", fn _ -> inspect(value) end)
      end)
    end)
    |> error_lines(nil)
    |> Enum.uniq()
    |> Enum.join("; ")
  end

  # Flattens traverse_errors/2 output into lines like "Roots path doesn't exist".
  # A field's value is a list of messages, a list of maps (one per record of a
  # has_many/embeds_many), or one map (has_one/embeds_one); maps recurse with the
  # field's name as a prefix.
  defp error_lines(errors, prefix) do
    Enum.flat_map(errors, fn {field, value} ->
      label = error_label(prefix, field)
      {nested, messages} = value |> List.wrap() |> Enum.split_with(&is_map/1)

      own = if messages == [], do: [], else: ["#{label} #{Enum.join(messages, ", ")}"]
      own ++ Enum.flat_map(nested, &error_lines(&1, label))
    end)
  end

  defp error_label(nil, field), do: Phoenix.Naming.humanize(field)

  defp error_label(prefix, field),
    do: "#{prefix} #{String.downcase(Phoenix.Naming.humanize(field))}"
end
