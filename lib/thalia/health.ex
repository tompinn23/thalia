defmodule Thalia.Health do
  @moduledoc """
  Library health: things in a library that need an admin's attention.

  > #### Stubs {: .warning}
  >
  > No libraries, so nothing to report.

  A summary is the API's `HealthSummary`:
  `%{library_id: 1, name: "Movies", counts: %{unmatched: 3, missing_files: 0, ...}}`,
  with a count for each of `categories/0`.

  A problem is the API's `HealthProblem`:

      %{
        item_id: 12 | nil,          # the title it concerns, to open it
        item_type: :movie | :show | :season | :episode | nil,
        file_id: 40 | nil,          # the file it concerns
        title: "…",
        subtitle: "2019" | nil,     # a year, or for files the file name
        path: "/mnt/media/…" | nil, # for files
        detail: "…" | nil           # why it's listed
      }

  Category ids are atoms here; the API spells them with hyphens
  (`:missing_files` is `missing-files`).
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

  @type category ::
          :unmatched
          | :missing_files
          | :no_artwork
          | :duplicates
          | :probe_failed
          | :trickplay_failed

  @type summary :: %{
          library_id: integer(),
          name: String.t(),
          counts: %{category() => non_neg_integer()}
        }

  @type problem :: %{
          item_id: integer() | nil,
          item_type: :movie | :show | :season | :episode | nil,
          file_id: integer() | nil,
          title: String.t(),
          subtitle: String.t() | nil,
          path: String.t() | nil,
          detail: String.t() | nil
        }

  @doc "The kinds of problem, in the order the page shows them."
  def categories, do: @categories

  @spec summaries(Scope.t()) :: [summary()]
  def summaries(%Scope{} = _scope), do: Stub.reply([])

  @doc "A page of one library's problems in one category. Options: `:offset`, `:limit`."
  @spec list_problems(Scope.t(), integer(), category(),
          offset: non_neg_integer(),
          limit: pos_integer()
        ) :: %{
          items: [problem()],
          total: non_neg_integer(),
          limit: pos_integer(),
          offset: non_neg_integer()
        }
  def list_problems(%Scope{} = _scope, _library_id, _category, opts \\ []) do
    Stub.reply(%{
      items: [],
      total: 0,
      limit: Keyword.get(opts, :limit, 100),
      offset: Keyword.get(opts, :offset, 0)
    })
  end
end
