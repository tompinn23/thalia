defmodule Thalia.Stub do
  @moduledoc """
  Marks what an unimplemented backend function returns.

      def get_library(%Scope{}, _id), do: Stub.reply(nil)
      def start_scan(%Scope{}, _id), do: Stub.not_implemented()

  Why not just return `nil`? Elixir's type checker reads function bodies:
  if `get_library/2` can only ever return `nil`, it warns that the caller's
  `%Library{} -> ...` branch can never match, and `mix precommit` treats
  warnings as errors. `reply/1` returns its argument unchanged, but in a way
  the checker can't see through, so callers can be written for the real thing.

  To find what's left to build: search the code for `Stub.`. When you
  implement a function, the `Stub` call goes away.
  """

  @doc "Returns `value`, typed as any term."
  def reply(value), do: :erlang.binary_to_term(:erlang.term_to_binary(value))

  @doc "`{:error, :not_implemented}`, typed as any term."
  def not_implemented, do: reply({:error, :not_implemented})
end
