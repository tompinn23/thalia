defmodule Thalia.Health do
  @moduledoc """
  Library health: things in a library that need an admin's attention.

  > #### Stubs {: .warning}
  >
  > No libraries, so nothing to report.

  A summary is `%{library_id: 1, name: "Movies", counts: %{unmatched: 3, ...}}`
  with a count for each of `categories/0`.

  A problem is:

      %{
        item_id: 12 | nil,
        item_type: :movie | :show | :season | :episode | nil,
        title: "…",
        subtitle: nil,
        path: "/mnt/media/…" | nil,
        detail: "…" | nil
      }
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @categories [
    %{id: :unmatched, label: "Unmatched", hint: "No provider ID"},
    %{id: :missing_files, label: "Missing files", hint: "Not on disk"},
    %{id: :no_artwork, label: "No artwork", hint: "No poster"},
    %{id: :duplicates, label: "Duplicates", hint: "Same title twice"},
    %{id: :probe_failed, label: "Unreadable", hint: "Failed probing"},
    %{id: :trickplay_failed, label: "Trickplay failed", hint: "No thumbnails"}
  ]

  @doc "The kinds of problem, in the order the page shows them."
  def categories, do: @categories

  @spec summaries(Scope.t()) :: [map()]
  def summaries(%Scope{} = _scope), do: Stub.reply([])

  @doc "A page of one library's problems in one category."
  @spec list_problems(Scope.t(), integer(), atom(), keyword()) :: %{
          items: [map()],
          total: non_neg_integer()
        }
  def list_problems(%Scope{} = _scope, _library_id, _category, _opts \\ []) do
    Stub.reply(%{items: [], total: 0})
  end
end
