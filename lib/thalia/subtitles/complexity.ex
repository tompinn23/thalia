defmodule Thalia.Subtitles.Complexity do
  @moduledoc """
  How much an ASS script asks of whatever draws it, from its events' override tags, how many
  there are a minute and how many are on screen at once. Pure.

    * `:typeset` - drawings, transforms, movement, clips or karaoke, or very dense or crowded:
      signs and songs, which a player converting to WebVTT can't show
    * `:styled` - some positioning, fades, colours or rotation, at normal density
    * `:plain` - dialogue only
  """

  @type level :: :plain | :styled | :typeset

  @typeset_events_per_minute 150
  @typeset_at_once 12

  @typeset_tags [
    ~r/\\p[1-9]/,
    ~r/\\t\(/,
    ~r/\\move\(/,
    ~r/\\i?clip\(/,
    ~r/\\(?:k[fo]?|K)\d/
  ]
  @styled_tags [
    ~r/\\(?:pos|org)\(|\\an?\d/,
    ~r/\\fade?\(/,
    ~r/\\[1-4]?c&|\\[1-4]a&|\\alpha&/,
    ~r/\\fr[xyz]?-?\d/
  ]

  @doc "The level of an ASS script; one without events is `:plain`."
  @spec classify(String.t()) :: level()
  def classify(script) do
    events = events(script)

    case events do
      [] ->
        :plain

      events ->
        blocks = Enum.flat_map(events, fn {_start, _end, text} -> overrides(text) end)
        first = events |> Enum.map(&elem(&1, 0)) |> Enum.min()
        last = events |> Enum.map(&elem(&1, 1)) |> Enum.max()
        per_minute = round(length(events) / max(1.0, (last - first) / 60_000))

        cond do
          any_tag?(blocks, @typeset_tags) or per_minute >= @typeset_events_per_minute or
              at_once(events) >= @typeset_at_once ->
            :typeset

          any_tag?(blocks, @styled_tags) ->
            :styled

          true ->
            :plain
        end
    end
  end

  # The [Events] section's Dialogue lines as {start_ms, end_ms, text}, laid out by its Format
  # line; lines without valid times are skipped.
  defp events(script) do
    script
    |> String.split(~r/\R/)
    |> Enum.map(&String.trim/1)
    |> Enum.reduce({nil, false, []}, fn
      "[" <> _ = section, {_format, _in_events, acc} ->
        {nil, String.downcase(section) == "[events]", acc}

      _line, {_format, false, _acc} = state ->
        state

      line, {format, true, acc} ->
        cond do
          prefixed?(line, "format:") ->
            fields =
              line |> String.slice(7..-1//1) |> String.split(",") |> Enum.map(&field_name/1)

            {fields, true, acc}

          format && prefixed?(line, "dialogue:") ->
            {format, true, dialogue(format, String.slice(line, 9..-1//1), acc)}

          true ->
            {format, true, acc}
        end
    end)
    |> elem(2)
  end

  defp field_name(field), do: field |> String.trim() |> String.downcase()

  defp prefixed?(line, prefix),
    do: String.downcase(String.slice(line, 0, String.length(prefix))) == prefix

  defp dialogue(format, rest, acc) do
    fields = String.split(rest, ",", parts: length(format))

    with true <- length(fields) == length(format),
         values = Map.new(Enum.zip(format, Enum.map(fields, &String.trim/1))),
         {:ok, start} <- time(values["start"]),
         {:ok, stop} when stop >= start <- time(values["end"]) do
      [{start, stop, values["text"] || ""} | acc]
    else
      _invalid -> acc
    end
  end

  # H:MM:SS.cc in ms.
  defp time(nil), do: :error

  defp time(value) do
    case Regex.run(~r/\A(\d+):(\d{1,2}):(\d{1,2})[.:](\d{1,3})\z/, value) do
      [_, h, m, s, fraction] ->
        ms = String.to_integer(String.pad_trailing(fraction, 3, "0"))

        {:ok,
         ((String.to_integer(h) * 60 + String.to_integer(m)) * 60 + String.to_integer(s)) * 1000 +
           ms}

      nil ->
        :error
    end
  end

  defp overrides(text), do: Regex.scan(~r/\{([^}]*)\}/, text, capture: :all_but_first)

  defp any_tag?(blocks, tags),
    do: Enum.any?(blocks, fn [block] -> Enum.any?(tags, &Regex.match?(&1, block)) end)

  # The most events on screen at the same moment; one ending as another starts isn't with it.
  defp at_once(events) do
    events
    |> Enum.flat_map(fn {start, stop, _text} -> [{start, 1}, {stop, -1}] end)
    |> Enum.sort()
    |> Enum.reduce({0, 0}, fn {_at, step}, {now, most} -> {now + step, max(most, now + step)} end)
    |> elem(1)
  end
end
