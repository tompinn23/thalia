defmodule Thalia.Lists do
  @moduledoc """
  Collections (shared, curated by admins) and playlists (each user's own,
  ordered). See `Thalia.Lists.ItemList`.

  Collections hold movies and shows; only admins change them. Playlists hold movies
  and episodes; only their owner sees or changes them.
  """

  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.Lists.ItemList
  alias Thalia.Media.{Item, ItemQuery}
  alias Thalia.Repo

  @type kind :: :collection | :playlist

  @covers 4
  @types %{collection: [:movie, :show], playlist: [:movie, :episode]}

  @doc "Every collection, or the user's playlists, by name."
  @spec list_lists(Scope.t(), kind()) :: [ItemList.t()]
  def list_lists(%Scope{} = scope, kind) do
    scope
    |> lists(kind)
    |> order_by([l], asc: fragment("lower(?)", l.name), asc: l.id)
    |> Repo.all()
    |> Enum.map(&with_counts/1)
  end

  @doc "A list and its items, in order, or nil."
  @spec get_list(Scope.t(), kind(), integer()) :: %{list: ItemList.t(), items: [Item.t()]} | nil
  def get_list(%Scope{} = scope, kind, id) do
    case fetch(scope, kind, id) do
      {:ok, list} ->
        user_id = scope.user.id

        items =
          ItemQuery.items(user_id)
          |> join(:inner, [item: i], m in "item_list_items",
            as: :member,
            on: m.item_id == i.id and m.list_id == ^list.id
          )
          |> order_by([member: m], asc: m.position)
          |> ItemQuery.all(user_id)

        %{list: with_counts(list), items: items}

      {:error, :not_found} ->
        nil
    end
  end

  @doc "Creates a playlist for the user, or (admins only) a collection."
  @spec create_list(Scope.t(), kind(), String.t()) ::
          {:ok, ItemList.t()} | {:error, :forbidden | Ecto.Changeset.t()}
  def create_list(%Scope{} = scope, kind, name) do
    with :ok <- may_edit(scope, kind) do
      owner_id = if kind == :playlist, do: scope.user.id

      %ItemList{kind: kind, owner_id: owner_id}
      |> ItemList.changeset(%{"name" => name})
      |> Repo.insert()
      |> case do
        {:ok, list} -> {:ok, with_counts(list)}
        error -> error
      end
    end
  end

  @doc "Changes `\"name\"` and/or `\"overview\"`."
  @spec update_list(Scope.t(), kind(), integer(), map()) ::
          {:ok, ItemList.t()} | {:error, :not_found | :forbidden | Ecto.Changeset.t()}
  def update_list(%Scope{} = scope, kind, id, attrs) do
    with {:ok, list} <- fetch_editable(scope, kind, id),
         {:ok, list} <- list |> ItemList.changeset(attrs) |> Repo.update() do
      {:ok, with_counts(list)}
    end
  end

  @spec delete_list(Scope.t(), kind(), integer()) :: :ok | {:error, :not_found | :forbidden}
  def delete_list(%Scope{} = scope, kind, id) do
    with {:ok, list} <- fetch_editable(scope, kind, id) do
      Repo.delete!(list)
      :ok
    end
  end

  @doc """
  Adds items to the end of a list, skipping ones already in it. Returns how
  many were new. Collections that follow TMDB refuse (`{:error, :follows_tmdb}`), and
  items of the wrong type (`{:error, :wrong_item_type}`) or that don't exist
  (`{:error, :not_found}`) add nothing.
  """
  @spec add_items(Scope.t(), kind(), integer(), [integer()]) ::
          {:ok, %{added: non_neg_integer(), list: ItemList.t()}}
          | {:error, :not_found | :forbidden | :follows_tmdb | :wrong_item_type}
  def add_items(%Scope{} = scope, kind, id, item_ids) do
    with {:ok, list} <- fetch_editable(scope, kind, id),
         :ok <- manual(list),
         :ok <- check_items(kind, item_ids) do
      Repo.transact(fn ->
        present = MapSet.new(member_ids(list.id))
        new = item_ids |> Enum.uniq() |> Enum.reject(&MapSet.member?(present, &1))
        insert_members(list.id, new, next_position(list.id))
        {:ok, %{added: length(new), list: with_counts(touch!(list))}}
      end)
    end
  end

  @spec remove_item(Scope.t(), kind(), integer(), integer()) ::
          :ok | {:error, :not_found | :forbidden | :follows_tmdb}
  def remove_item(%Scope{} = scope, kind, id, item_id) do
    with {:ok, list} <- fetch_editable(scope, kind, id),
         :ok <- manual(list) do
      case from(m in "item_list_items", where: m.list_id == ^list.id and m.item_id == ^item_id)
           |> Repo.delete_all() do
        {0, _} ->
          {:error, :not_found}

        {_removed, _} ->
          touch!(list)
          :ok
      end
    end
  end

  @doc """
  Sets what's in a playlist, and in what order: the whole list of item ids.
  Use it to reorder, or to remove several at once.
  """
  @spec set_items(Scope.t(), integer(), [integer()]) ::
          {:ok, ItemList.t()} | {:error, :not_found | :wrong_item_type}
  def set_items(%Scope{} = scope, playlist_id, item_ids) do
    with {:ok, list} <- fetch_editable(scope, :playlist, playlist_id),
         :ok <- check_items(:playlist, item_ids) do
      Repo.transact(fn ->
        from(m in "item_list_items", where: m.list_id == ^list.id) |> Repo.delete_all()
        insert_members(list.id, Enum.uniq(item_ids), 0)
        {:ok, with_counts(touch!(list))}
      end)
    end
  end

  # The lists of this kind the user may see: every collection, their own playlists.
  @spec lists(Scope.t(), kind()) :: Ecto.Query.t()
  defp lists(_scope, :collection), do: from(l in ItemList, where: l.kind == :collection)

  defp lists(scope, :playlist),
    do: from(l in ItemList, where: l.kind == :playlist and l.owner_id == ^scope.user.id)

  @spec fetch(Scope.t(), kind(), integer()) :: {:ok, ItemList.t()} | {:error, :not_found}
  defp fetch(scope, kind, id) do
    case scope |> lists(kind) |> where([l], l.id == ^id) |> Repo.one() do
      nil -> {:error, :not_found}
      list -> {:ok, list}
    end
  end

  @spec fetch_editable(Scope.t(), kind(), integer()) ::
          {:ok, ItemList.t()} | {:error, :not_found | :forbidden}
  defp fetch_editable(scope, kind, id) do
    with :ok <- may_edit(scope, kind), do: fetch(scope, kind, id)
  end

  # Playlists are their owner's (lists/2 only finds those); collections are admins'.
  @spec may_edit(Scope.t(), kind()) :: :ok | {:error, :forbidden}
  defp may_edit(_scope, :playlist), do: :ok

  defp may_edit(scope, :collection),
    do: if(Scope.admin?(scope), do: :ok, else: {:error, :forbidden})

  @spec manual(ItemList.t()) :: :ok | {:error, :follows_tmdb}
  defp manual(%ItemList{source: :tmdb}), do: {:error, :follows_tmdb}
  defp manual(%ItemList{}), do: :ok

  @spec check_items(kind(), [integer()]) :: :ok | {:error, :not_found | :wrong_item_type}
  defp check_items(kind, item_ids) do
    types =
      from(i in Item, where: i.id in ^item_ids, select: {i.id, i.type})
      |> Repo.all()
      |> Map.new()

    cond do
      Enum.any?(item_ids, &(not Map.has_key?(types, &1))) -> {:error, :not_found}
      Enum.any?(Map.values(types), &(&1 not in @types[kind])) -> {:error, :wrong_item_type}
      true -> :ok
    end
  end

  @spec member_ids(integer()) :: [integer()]
  defp member_ids(list_id),
    do: Repo.all(from(m in "item_list_items", where: m.list_id == ^list_id, select: m.item_id))

  @spec next_position(integer()) :: non_neg_integer()
  defp next_position(list_id) do
    from(m in "item_list_items",
      where: m.list_id == ^list_id,
      select: coalesce(max(m.position) + 1, 0)
    )
    |> Repo.one!()
  end

  @spec insert_members(integer(), [integer()], non_neg_integer()) :: {non_neg_integer(), nil}
  defp insert_members(list_id, item_ids, first_position) do
    now = DateTime.utc_now(:second)

    rows =
      item_ids
      |> Enum.with_index(first_position)
      |> Enum.map(fn {item_id, position} ->
        %{list_id: list_id, item_id: item_id, position: position, added_at: now}
      end)

    Repo.insert_all("item_list_items", rows)
  end

  @spec touch!(ItemList.t()) :: ItemList.t()
  defp touch!(list),
    do: list |> Ecto.Changeset.change(updated_at: DateTime.utc_now(:second)) |> Repo.update!()

  @spec with_counts(ItemList.t()) :: ItemList.t()
  defp with_counts(list) do
    members = from(m in "item_list_items", where: m.list_id == ^list.id)

    covers =
      from(m in members, order_by: m.position, limit: @covers, select: m.item_id)
      |> Repo.all()

    %{list | item_count: Repo.aggregate(members, :count), cover_item_ids: covers}
  end
end
