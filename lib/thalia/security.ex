defmodule Thalia.Security do
  @moduledoc """
  Signing keys and the audit log (admin). See `Thalia.Security.Key` and
  `Thalia.Security.AuditEvent`.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; `rotate_keys/2` returns `{:error, :not_implemented}`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Security.{AuditEvent, Key}
  alias Thalia.Stub

  @alarming ~w(sign_in_failed sign_in_throttled refresh_token_reused code_replayed device_denied)

  @doc "Audit event types worth highlighting."
  def alarming?(type), do: type in @alarming

  @spec list_keys(Scope.t()) :: [Key.t()]
  def list_keys(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  Makes a new signing key, published at once and signing ten minutes later.
  With `immediate: true` (for a key that got out) the old keys stop at once,
  signing everyone out. Returns the new access-token key's id.
  """
  @spec rotate_keys(Scope.t(), immediate: boolean()) ::
          {:ok, String.t()} | {:error, :not_implemented}
  def rotate_keys(%Scope{} = _scope, _opts), do: Stub.not_implemented()

  @doc "A page of audit events, newest first (the API's `AuditPage`). Options: `:offset`, `:limit`."
  @spec list_audit_events(Scope.t(), keyword()) :: %{
          items: [AuditEvent.t()],
          total: non_neg_integer(),
          limit: pos_integer(),
          offset: non_neg_integer()
        }
  def list_audit_events(%Scope{} = _scope, opts \\ []) do
    Stub.reply(%{
      items: [],
      total: 0,
      limit: Keyword.get(opts, :limit, 100),
      offset: Keyword.get(opts, :offset, 0)
    })
  end
end
