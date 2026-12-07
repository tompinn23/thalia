defmodule Thalia.Scanner.ItemSync do
  @moduledoc """
  Writes an `Organize` plan to a library's `items` and `item_files`, so the database
  ends up holding exactly the plan.

  Items are matched to stored rows by `key`: new keys are inserted, changed items are
  updated, unchanged ones aren't written (their `updated_at` stays), and stored items
  whose key is no longer planned are deleted, their children and links with them. Links
  are diffed the same way. It all happens in one transaction, so a failure leaves the
  library as it was.

  Last, every item's `added_at` and `content_updated_at` are set from the files linked to
  it or anything below it: when the first was added, and when the newest was written
  (a modification time in the future counts as when the scan saw it).
  """

  import Ecto.Query

  alias Thalia.Media.Item
  alias Thalia.Repo
  alias Thalia.Scanner.Organize

  # Parents are saved before their children, which need the parent's id.
  @depth %{show: 0, movie: 0, audiobook: 0, season: 1, episode: 2}

  @typedoc "An `item_files` row: `{item_id, file_id}`."
  @type link :: {integer(), integer()}

  @typedoc "What a sync changed. `removed` includes the children deleted with an item."
  @type counts :: %{
          created: non_neg_integer(),
          updated: non_neg_integer(),
          removed: non_neg_integer(),
          links_added: non_neg_integer(),
          links_removed: non_neg_integer()
        }

  @doc """
  Makes the library's items and links match `plan`. Raises, and rolls everything back,
  if a write fails.
  """
  @spec sync(integer(), Organize.plan()) :: {:ok, counts()}
  def sync(library_id, plan) do
    Repo.transact(fn ->
      existing = existing(library_id)

      saved =
        plan.nodes
        |> parents_first()
        |> Enum.reduce(%{ids: %{}, created: 0, updated: 0}, fn node, acc ->
          {result, id} = save_node(node, existing, acc.ids, library_id)
          acc = %{acc | ids: Map.put(acc.ids, node.key, id)}

          case result do
            :created -> %{acc | created: acc.created + 1}
            :updated -> %{acc | updated: acc.updated + 1}
            :unchanged -> acc
          end
        end)

      wanted = wanted_links(plan.links, saved.ids)
      stored = stored_links(library_id)
      added = MapSet.difference(wanted, stored)
      removed = MapSet.difference(stored, wanted)

      Repo.insert_all(
        "item_files",
        Enum.map(added, fn {item_id, file_id} -> %{item_id: item_id, file_id: file_id} end)
      )

      Enum.each(removed, fn {item_id, file_id} ->
        from(l in "item_files", where: l.item_id == ^item_id and l.file_id == ^file_id)
        |> Repo.delete_all()
      end)

      gone_ids =
        for {key, item} <- existing, not Map.has_key?(plan.nodes, key), do: item.id

      from(i in Item, where: i.id in ^gone_ids) |> Repo.delete_all()
      roll_up_file_times!(library_id)

      {:ok,
       %{
         created: saved.created,
         updated: saved.updated,
         removed: length(gone_ids),
         links_added: MapSet.size(added),
         links_removed: MapSet.size(removed)
       }}
    end)
  end

  @roll_up_file_times """
  WITH RECURSIVE sub(top_id, id) AS (
    SELECT id, id FROM items WHERE library_id = ?1
    UNION ALL
    SELECT sub.top_id, c.id FROM items c JOIN sub ON c.parent_id = sub.id
  ),
  times AS (
    SELECT sub.top_id, min(f.added_at) AS added, max(min(f.mtime, f.updated_at)) AS updated
    FROM sub
    JOIN item_files l ON l.item_id = sub.id
    JOIN media_files f ON f.id = l.file_id
    GROUP BY sub.top_id
  )
  UPDATE items SET added_at = times.added, content_updated_at = times.updated
  FROM times
  WHERE items.id = times.top_id
    AND (items.added_at IS NOT times.added OR items.content_updated_at IS NOT times.updated)
  """

  @spec roll_up_file_times!(integer()) :: Exqlite.Result.t()
  defp roll_up_file_times!(library_id), do: Repo.query!(@roll_up_file_times, [library_id])

  # Inserts or updates one node; returns what happened and its id. `ids` must already
  # hold its parent's id.
  @spec save_node(
          Organize.item_node(),
          %{String.t() => Item.t()},
          %{String.t() => integer()},
          integer()
        ) :: {:created | :updated | :unchanged, integer()}
  defp save_node(node, existing, ids, library_id) do
    parent_id =
      case node.parent_key do
        nil -> nil
        key -> Map.fetch!(ids, key)
      end

    attrs = node |> Map.delete(:parent_key) |> Map.put(:parent_id, parent_id)

    case Map.fetch(existing, node.key) do
      :error ->
        # The file-time roll-up replaces this at the end of the sync.
        now = DateTime.utc_now(:second)

        item =
          %Item{library_id: library_id, content_updated_at: now}
          |> Ecto.Changeset.change(attrs)
          |> Repo.insert!()

        {:created, item.id}

      {:ok, item} ->
        changeset = Ecto.Changeset.change(item, attrs)

        if map_size(changeset.changes) == 0 do
          {:unchanged, item.id}
        else
          Repo.update!(changeset)
          {:updated, item.id}
        end
    end
  end

  @spec parents_first(%{String.t() => Organize.item_node()}) :: [Organize.item_node()]
  defp parents_first(nodes) do
    nodes
    |> Map.values()
    |> Enum.sort_by(fn x -> Map.fetch!(@depth, x.type) end)
  end

  # The library's stored items by key.
  @spec existing(integer()) :: %{String.t() => Item.t()}
  defp existing(library_id) do
    from(i in Item, where: i.library_id == ^library_id)
    |> Repo.all()
    |> Map.new(fn item -> {item.key, item} end)
  end

  @spec stored_links(integer()) :: MapSet.t(link())
  defp stored_links(library_id) do
    from(l in "item_files",
      join: i in Item,
      on: i.id == l.item_id,
      where: i.library_id == ^library_id,
      select: {l.item_id, l.file_id}
    )
    |> Repo.all()
    |> MapSet.new()
  end

  # The plan's `{file_id, key}` links as rows, with keys turned into the saved ids.
  @spec wanted_links([{integer(), String.t()}], %{String.t() => integer()}) ::
          MapSet.t(link())
  defp wanted_links(links, ids) do
    MapSet.new(links, fn {file_id, key} -> {Map.fetch!(ids, key), file_id} end)
  end
end
