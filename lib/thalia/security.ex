defmodule Thalia.Security do
  @moduledoc """
  Signing keys and the audit log (admin). See `Thalia.Security.Key` and
  `Thalia.Security.AuditEvent`.

  The contexts record what happens where it happens (`record/2`): sign-ins, account and
  device changes, apps, key rotations, settings, reused refresh tokens and replayed codes.
  Events are kept for 90 days; older ones are deleted as new ones come.
  """

  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.OAuth.Keys
  alias Thalia.Repo
  alias Thalia.Security.{AuditEvent, Key}

  @keep_days 90

  @alarming ~w(sign_in_failed sign_in_throttled refresh_token_reused code_replayed device_denied)

  @doc "Audit event types worth highlighting."
  def alarming?(type), do: type in @alarming

  @doc """
  The signing keys, newest first: signing, pending and retiring ones (`Thalia.OAuth.Keys`).
  They sign access tokens and id_tokens; media URLs are signed with a key derived from the
  endpoint's `secret_key_base` (`Thalia.MediaTokens`), which isn't listed or rotated here.
  """
  @spec list_keys(Scope.t()) :: [Key.t()]
  def list_keys(%Scope{} = _scope) do
    for key <- Keys.list() do
      %Key{
        kid: key.kid,
        use: :access_token,
        created_at: key.created_at,
        activates_at: key.activates_at,
        retired_at: key.retired_at
      }
    end
  end

  @doc """
  Makes a new signing key, published at once and signing ten minutes later.
  The old keys verify what they signed until it expires. With `immediate: true` (for a key
  that got out) they stop at once, and every access token they signed with them: apps refresh
  theirs. Returns the new key's id.
  """
  @spec rotate_keys(Scope.t(), immediate: boolean()) :: {:ok, String.t()}
  def rotate_keys(%Scope{} = scope, opts) do
    immediate = Keyword.get(opts, :immediate, false)
    kid = Keys.rotate(immediate)
    detail = if immediate, do: "#{kid}, old keys revoked at once", else: kid
    record("keys_rotated", user: scope.user, by: scope, detail: detail)
    {:ok, kid}
  end

  @doc """
  Records an audit event of `type` (see `Thalia.Security.AuditEvent`). Options:

    * `:user` - the account it concerns
    * `:username` - the name given, when there's no account (a failed sign-in)
    * `:by` - the scope of the request it happened in: the client's address, and the actor
      when that's someone other than `:user` (an admin)
    * `:ip` - the client's address, where there's no scope (`Plug.Conn.remote_ip`'s tuple)
    * `:detail` - anything else worth knowing
  """
  @spec record(String.t(), keyword()) :: :ok
  def record(type, opts) do
    user = opts[:user]
    by = opts[:by]
    actor = by && by.user

    ip =
      cond do
        by -> by.ip
        opts[:ip] -> opts[:ip] |> :inet.ntoa() |> to_string()
        true -> nil
      end

    now = DateTime.utc_now(:second)

    Repo.insert!(%AuditEvent{
      at: now,
      type: type,
      user_id: user && user.id,
      username: (user && user.username) || opts[:username],
      actor_id: if(actor && (user == nil or actor.id != user.id), do: actor.id),
      ip: ip,
      detail: opts[:detail] && String.slice(opts[:detail], 0, 500)
    })

    Repo.delete_all(from e in AuditEvent, where: e.at < ^DateTime.add(now, -@keep_days, :day))
    :ok
  end

  @doc "A page of audit events, newest first (the API's `AuditPage`). Options: `:offset`, `:limit`."
  @spec list_audit_events(Scope.t(), keyword()) :: %{
          items: [AuditEvent.t()],
          total: non_neg_integer(),
          limit: pos_integer(),
          offset: non_neg_integer()
        }
  def list_audit_events(%Scope{} = _scope, opts \\ []) do
    limit = Keyword.get(opts, :limit, 100)
    offset = Keyword.get(opts, :offset, 0)

    items =
      Repo.all(
        from e in AuditEvent, order_by: [desc: e.at, desc: e.id], limit: ^limit, offset: ^offset
      )

    %{items: items, total: Repo.aggregate(AuditEvent, :count), limit: limit, offset: offset}
  end
end
