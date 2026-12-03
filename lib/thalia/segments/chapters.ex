defmodule Thalia.Segments.Chapters do
  @moduledoc """
  Segments from chapter titles: a chapter called "Intro", "Opening", "Credits", "Previously on"
  and the like, of a plausible length and in a plausible place. Intros and recaps only count in
  episodes; credits in movies too.
  """

  alias Thalia.Media.Chapter

  @exact 0.9
  @contains 0.6

  @intro MapSet.new(
           ~w(intro opening op title) ++
             ["title sequence", "main title", "opening credits", "opening titles"]
         )
  @credits MapSet.new(
             ~w(credits ending ed outro) ++
               ["end credits", "closing credits", "end titles", "closing titles"]
           )
  @recap MapSet.new(["recap", "previously", "previously on"])

  @min_ms 5_000
  @max_intro_ms 4 * 60_000
  @max_recap_ms 4 * 60_000

  @type found :: %{
          type: :intro | :credits | :recap,
          start_ms: non_neg_integer(),
          end_ms: non_neg_integer(),
          source: :chapter,
          confidence: float()
        }

  @doc "The recap, intro and credits the chapters name, the first of each kind, in that order."
  @spec classify([Chapter.t()], boolean(), non_neg_integer() | nil) :: [found()]
  def classify(chapters, episode?, duration_ms) do
    duration = duration_ms || 0

    found =
      Enum.reduce(chapters, %{}, fn chapter, found ->
        title = normalise(chapter.title)
        length = chapter.end_ms - chapter.start_ms
        position = if duration > 0, do: chapter.start_ms / duration, else: 0

        if title == "" or length < @min_ms do
          found
        else
          intro? = episode? and length <= @max_intro_ms and position < 0.6
          recap? = episode? and length <= @max_recap_ms and position < 0.3
          recap = if MapSet.member?(@recap, title), do: @exact, else: 0

          found
          |> put_new(:intro, intro?, intro_confidence(title), chapter, duration)
          |> put_new(:recap, recap?, recap, chapter, duration)
          |> put_new(:credits, position >= 0.5, credits_confidence(title), chapter, duration)
        end
      end)

    for type <- [:recap, :intro, :credits], segment = found[type], do: segment
  end

  # The chapter as the type's segment, unless there's one already, it's out of place, or its
  # title doesn't name the type (confidence 0).
  defp put_new(found, type, in_place?, confidence, chapter, duration) do
    if in_place? and confidence > 0 and not Map.has_key?(found, type) do
      stop = if duration > 0, do: min(chapter.end_ms, duration), else: chapter.end_ms

      Map.put(found, type, %{
        type: type,
        start_ms: chapter.start_ms,
        end_ms: stop,
        source: :chapter,
        confidence: confidence
      })
    else
      found
    end
  end

  defp intro_confidence(title) do
    cond do
      MapSet.member?(@intro, title) -> @exact
      String.ends_with?(title, " opening credits") -> @contains
      true -> 0
    end
  end

  defp credits_confidence(title) do
    cond do
      MapSet.member?(@credits, title) -> @exact
      String.ends_with?(title, [" end credits", " closing credits"]) -> @contains
      true -> 0
    end
  end

  # "Opening Credits!" -> "opening credits"
  defp normalise(nil), do: ""

  defp normalise(title),
    do: title |> String.downcase() |> String.replace(~r/[^\p{L}\p{N}]+/u, " ") |> String.trim()
end
