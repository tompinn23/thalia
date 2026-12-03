defmodule Thalia.Segments.Matcher.NIF do
  @moduledoc """
  The fingerprint NIF (c_src/thalia_fingerprint.c), built by the Makefile into `priv/native`.
  Use `Thalia.Segments.Matcher`.
  """
  @on_load :load_nif

  def load_nif do
    :code.priv_dir(:thalia)
    |> :filename.join(~c"native/thalia_fingerprint")
    |> :filename.nativename()
    |> :erlang.load_nif(0)
  end

  @doc """
  The longest stretch fingerprints `a` and `b` (32-bit little-endian items) share, of at least
  `min_items`, with `b` shifted against `a` by at most `max_shift` items:
  `{a_start, a_end, b_start, b_end, matched}` (ends inclusive) or nil. The C source says what
  matches. Runs on a dirty CPU scheduler.
  """
  def longest_shared(_a, _b, _max_shift, _min_items), do: :erlang.nif_error(:not_loaded)
end
