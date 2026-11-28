defmodule Thalia.Scanner.SortTitles do
  @moduledoc """
  Sort and identity strings for titles. Accents are dropped ("Amélie" -> "amelie"); letters
  and digits of any script are kept, so non-Latin titles don't collapse to "".
  """

  @doc """
  The sort title: lower case, no leading article, punctuation as single spaces.
  `"The Office (US)"` -> `"office us"`. A title with no letters or digits stays as it is.
  """
  @spec of(String.t()) :: String.t()
  def of(title) do
    folded =
      fold(title)
      |> String.trim()

    folded
    |> String.replace(~r/^(?:the|a|an)\s+/u, "", global: false)
    |> String.replace(~r/[^\p{L}\p{N}]+/u, " ")
    |> String.trim()
    |> case do
      "" -> folded
      sorted -> sorted
    end
  end

  @doc """
  The identity part of an item key: like `of/1` but keeps the article and drops all
  non-letters, so `"The Office"` (`"theoffice"`) differs from `"Office"`.
  """
  @spec key_of(String.t()) :: String.t()
  def key_of(title) do
    title
    |> fold()
    |> String.replace(~r/[^\p{L}\p{N}]+/u, "")
  end

  @doc "A number padded for sorting as text, so season 2 sorts before 10: `2` -> `\"00002\"`."
  @spec number(non_neg_integer()) :: String.t()
  def number(n), do: Integer.to_string(n) |> String.pad_leading(5, "0")

  # Lower case without accents: NFD splits "é" into "e" plus a mark, then marks are dropped.
  @spec fold(String.t()) :: String.t()
  defp fold(title) do
    title
    |> String.normalize(:nfd)
    |> String.replace(~r/\p{Mn}/u, "")
    |> String.downcase()
  end
end
