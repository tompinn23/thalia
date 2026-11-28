defmodule ThaliaWeb.API.JSONHelpers do
  @moduledoc """
  Conversions shared by the `ThaliaWeb.API.*JSON` views: from Elixir's
  domain types to calliope's wire format.

    * timestamps are ISO 8601 strings in UTC (`datetime/1`)
    * dates are ISO 8601 strings (`date/1`)
    * enums are lower-case strings (`enum/1`), or upper case where the spec
      says so (`upcase_enum/1`, e.g. `"DIRECT"`)
  """

  @doc "A `DateTime` as `\"2024-05-01T12:30:00Z\"`; nil stays nil."
  def datetime(nil), do: nil
  def datetime(%DateTime{} = at), do: DateTime.to_iso8601(at)

  @doc "A `Date` as `\"2024-05-01\"`; nil stays nil."
  def date(nil), do: nil
  def date(%Date{} = date), do: Date.to_iso8601(date)

  @doc "`:missing_files` -> `\"missing_files\"`; nil stays nil."
  def enum(nil), do: nil
  def enum(atom) when is_atom(atom), do: Atom.to_string(atom)

  @doc "`:dolby_vision_hdr10` -> `\"DOLBY_VISION_HDR10\"`; nil stays nil."
  def upcase_enum(nil), do: nil
  def upcase_enum(atom) when is_atom(atom), do: atom |> Atom.to_string() |> String.upcase()
end
