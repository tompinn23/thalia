# Dialyzer warnings that are the toolchain's, not the code's.
#
# MapSet isn't opaque (see the comment above `@type t` in Elixir's map_set.ex): an empty
# `%MapSet{}` is a literal `%{}` inside, while OTP 29's Dialyzer wants the opaque `:sets.set()`
# that `MapSet.put/2` and `MapSet.member?/2` take. Every MapSet built here and handed to them is
# flagged; only the opaque-call warnings of the files that do so are ignored.
[
  {"lib/thalia/media/library_naming.ex", :call_without_opaque},
  {"lib/thalia/probe/matroska.ex", :call_with_opaque},
  {"lib/thalia/probe/matroska.ex", :call_without_opaque},
  {"lib/thalia/scanner/naming_template.ex", :call_without_opaque},
  {"lib/thalia/trickplay/queue.ex", :call_without_opaque}
]
