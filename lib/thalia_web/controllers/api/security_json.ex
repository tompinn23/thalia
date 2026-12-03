defmodule ThaliaWeb.API.SecurityJSON do
  @moduledoc "The audit log as the API's `AuditPage`, and signing keys as its `KeyInfo`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Security.{AuditEvent, Key}

  def audit(%{page: page}) do
    %{
      items: Enum.map(page.items, &event/1),
      total: page.total,
      limit: page.limit,
      offset: page.offset
    }
  end

  def keys(%{keys: keys}), do: Enum.map(keys, &key/1)

  defp event(%AuditEvent{} = e) do
    %{
      id: e.id,
      at: datetime(e.at),
      type: e.type,
      userId: e.user_id,
      username: e.username,
      actorId: e.actor_id,
      ip: e.ip,
      detail: e.detail
    }
  end

  defp key(%Key{} = k) do
    %{
      kid: k.kid,
      use: k.use |> Atom.to_string() |> String.replace("_", "-"),
      createdAt: datetime(k.created_at),
      activatesAt: datetime(k.activates_at),
      retiredAt: datetime(k.retired_at)
    }
  end
end
