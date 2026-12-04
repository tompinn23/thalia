defmodule Thalia.Metadata do
  @moduledoc """
  Metadata (admin): the chain of providers asked about each show, season and movie, in
  order. Earlier providers win; later ones only fill the gaps (`Thalia.Metadata.Info.fill/2`).
  See `Thalia.Metadata.Provider` and `Thalia.Metadata.ProviderConfig`.
  """

  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.Media.Library

  alias Thalia.Metadata.{
    Fanart,
    ItemMetadata,
    Local,
    Person,
    ProviderConfig,
    Radarr,
    Refresher,
    Sonarr
  }

  alias Thalia.Repo

  @modules %{local: Local, sonarr: Sonarr, radarr: Radarr, fanart: Fanart}

  @doc "Every provider, in chain order."
  @spec list_providers(Scope.t()) :: [ProviderConfig.t()]
  def list_providers(%Scope{} = _scope) do
    Repo.all(from p in ProviderConfig, order_by: [p.position, p.id])
  end

  @doc "A changeset for the add form: a new Sonarr unless `attrs` says otherwise."
  @spec change_new_provider(map()) :: Ecto.Changeset.t()
  def change_new_provider(attrs \\ %{}) do
    ProviderConfig.create_changeset(%ProviderConfig{kind: :sonarr}, attrs)
  end

  @doc "A changeset for a provider's edit form."
  @spec change_provider(ProviderConfig.t(), map()) :: Ecto.Changeset.t()
  def change_provider(%ProviderConfig{} = config, attrs \\ %{}) do
    ProviderConfig.update_changeset(config, attrs)
  end

  @doc "Adds a Sonarr, Radarr or fanart.tv at the end of the chain."
  @spec create_provider(Scope.t(), map()) ::
          {:ok, ProviderConfig.t()} | {:error, Ecto.Changeset.t()}
  def create_provider(%Scope{} = _scope, attrs) do
    position = Repo.one(from p in ProviderConfig, select: max(p.position)) || -1

    %ProviderConfig{position: position + 1}
    |> ProviderConfig.create_changeset(attrs)
    |> Repo.insert()
  end

  @doc "Changes a provider's name, URL, key or whether it's used."
  @spec update_provider(Scope.t(), integer(), map()) ::
          {:ok, ProviderConfig.t()} | {:error, :not_found | Ecto.Changeset.t()}
  def update_provider(%Scope{} = _scope, id, attrs) do
    with {:ok, config} <- fetch_provider(id) do
      config |> ProviderConfig.update_changeset(attrs) |> Repo.update()
    end
  end

  @doc "Removes a Sonarr, Radarr or fanart.tv. The local provider stays: switch it off instead."
  @spec delete_provider(Scope.t(), integer()) ::
          {:ok, ProviderConfig.t()} | {:error, :not_found | :local_provider}
  def delete_provider(%Scope{} = _scope, id) do
    case fetch_provider(id) do
      {:ok, %ProviderConfig{kind: :local}} -> {:error, :local_provider}
      {:ok, config} -> Repo.delete(config)
      {:error, :not_found} -> {:error, :not_found}
    end
  end

  @doc "Puts the providers in this order. `ids` must be every provider's id, once."
  @spec reorder_providers(Scope.t(), [integer()]) :: :ok | {:error, :not_found}
  def reorder_providers(%Scope{} = _scope, ids) do
    existing = Repo.all(from p in ProviderConfig, select: p.id)

    if Enum.sort(ids) == Enum.sort(existing) do
      Repo.transaction(fn ->
        ids
        |> Enum.with_index()
        |> Enum.each(fn {id, position} ->
          from(p in ProviderConfig, where: p.id == ^id)
          |> Repo.update_all(set: [position: position])
        end)
      end)

      :ok
    else
      {:error, :not_found}
    end
  end

  @doc """
  Asks the provider for everything it lists, as a refresh would first: an error when it
  can't be reached or rejects the key.
  """
  @spec test_provider(ProviderConfig.t()) :: :ok | {:error, String.t()}
  def test_provider(%ProviderConfig{} = config) do
    with {:ok, _loaded} <- module(config).load(provider_config(config)), do: :ok
  end

  @doc """
  Starts refreshing every show and movie of the library in the background, however fresh
  (see `Thalia.Metadata.Refresher` for how to follow it).
  """
  @spec refresh_library(Scope.t(), integer()) :: :ok | {:error, :not_found | :already_refreshing}
  def refresh_library(%Scope{} = _scope, library_id) do
    if Repo.get(Library, library_id), do: Refresher.start(library_id), else: {:error, :not_found}
  end

  @doc "The libraries whose metadata is being refreshed."
  @spec refreshing_libraries(Scope.t()) :: [integer()]
  def refreshing_libraries(%Scope{} = _scope), do: Refresher.running()

  @doc "An item's cast and crew, as its last refresh found them; empty when none is known."
  @spec people(integer()) :: [Person.t()]
  def people(item_id) do
    Repo.one(from m in ItemMetadata, where: m.item_id == ^item_id, select: m.people) || []
  end

  @doc "The module implementing `Thalia.Metadata.Provider` for this provider."
  @spec module(ProviderConfig.t()) :: module()
  def module(%ProviderConfig{kind: kind}), do: Map.fetch!(@modules, kind)

  @doc "The `config` the provider's callbacks are given."
  @spec provider_config(ProviderConfig.t()) :: map()
  def provider_config(%ProviderConfig{kind: :local}), do: %{}
  def provider_config(%ProviderConfig{url: url, api_key: key}), do: %{url: url, key: key}

  defp fetch_provider(id) do
    case Repo.get(ProviderConfig, id) do
      nil -> {:error, :not_found}
      config -> {:ok, config}
    end
  end
end
