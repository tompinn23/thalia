defmodule Thalia.Security do
  @moduledoc """
  Signing keys and the audit log (admin).

  > #### Stubs {: .warning}
  >
  > Reads return empty data; `rotate_keys/2` returns `{:error, :not_implemented}`.

  A key is `%{kid: "…", use: :access_token | :media_url, state: :signing |
  :pending | :retiring | :retired, created_at: ~U[...], activates_at: ~U[...],
  retired_at: nil}`.

  An audit event is `%{id: 1, at: ~U[...], type: "sign_in_failed", username:
  "ana" | nil, ip: "10.0.0.4" | nil, detail: "…" | nil}`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @alarming ~w(sign_in_failed sign_in_throttled refresh_token_reused code_replayed device_denied)

  @doc "Audit event types worth highlighting."
  def alarming?(type), do: type in @alarming

  @spec list_keys(Scope.t()) :: [map()]
  def list_keys(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  Makes a new signing key. With `immediate: true` the old keys stop at once,
  signing everyone out; otherwise the new key starts signing in a few minutes.
  """
  @spec rotate_keys(Scope.t(), keyword()) :: :ok | {:error, term()}
  def rotate_keys(%Scope{} = _scope, _opts), do: Stub.not_implemented()

  @doc "A page of audit events, newest first. Options: `:offset`, `:limit`."
  @spec list_audit_events(Scope.t(), keyword()) :: %{items: [map()], total: non_neg_integer()}
  def list_audit_events(%Scope{} = _scope, _opts \\ []), do: Stub.reply(%{items: [], total: 0})
end
