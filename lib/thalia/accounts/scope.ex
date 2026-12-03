defmodule Thalia.Accounts.Scope do
  @moduledoc """
  Defines the scope of the caller to be used throughout the app.

  The `Thalia.Accounts.Scope` allows public interfaces to receive
  information about the caller, such as if the call is initiated from an
  end-user, and if so, which user. Additionally, such a scope can carry fields
  such as "super user" or other privileges for use in authorization checks,
  or to ensure specific code paths can only be accessed for a given scope.

  It is useful for logging as well as for scoping pubsub subscriptions and
  broadcasts when a caller subscribes to an interface or performs a particular
  action.

  Feel free to extend the fields on this struct to fit the needs of
  growing application requirements.
  """

  alias Thalia.Accounts.User

  @typedoc """
  `scopes` and `client_id` are set when the caller used an OAuth access
  token: what that token grants, and which app it was issued to. They're nil
  for the browser session, which may do whatever the user's role allows.
  `ip` is the client's address, for the audit log (`put_ip/2`); nil where there
  was no request (tasks, tests).
  """
  @type t :: %__MODULE__{
          user: User.t() | nil,
          scopes: [String.t()] | nil,
          client_id: String.t() | nil,
          ip: String.t() | nil
        }

  defstruct user: nil, scopes: nil, client_id: nil, ip: nil

  @doc """
  Creates a scope for the given user.

  Returns nil if no user is given.
  """
  def for_user(%User{} = user) do
    %__MODULE__{user: user}
  end

  def for_user(nil), do: nil

  @doc """
  The scope with the client's address (an `:inet` tuple, as `Plug.Conn.remote_ip` and a
  socket's peer data have it). A nil scope (no one signed in) stays nil.
  """
  @spec put_ip(t() | nil, :inet.ip_address()) :: t() | nil
  def put_ip(nil, _ip), do: nil
  def put_ip(%__MODULE__{} = scope, ip), do: %{scope | ip: ip |> :inet.ntoa() |> to_string()}

  @doc "A scope for a request made with an access token."
  def for_token(%User{} = user, scopes, client_id) when is_list(scopes) do
    %__MODULE__{user: user, scopes: scopes, client_id: client_id}
  end

  @doc """
  Whether the caller may use `oauth_scope` (like "library:read"): a browser
  session if the account's role has it (`Thalia.OAuth.role_scopes/1`), a
  token only if it was granted it.
  """
  def allows?(%__MODULE__{scopes: nil, user: user}, oauth_scope),
    do: oauth_scope in Thalia.OAuth.role_scopes(user)

  def allows?(%__MODULE__{scopes: scopes}, oauth_scope), do: oauth_scope in scopes

  @doc "Whether the caller may do admin things: an admin, and for a token, the admin scope."
  def admin?(%__MODULE__{user: %User{role: "admin"}} = scope), do: allows?(scope, "admin")
  def admin?(_scope), do: false
end
