defmodule Thalia.Setup do
  @moduledoc """
  First run: creating the first admin on a server that has no accounts yet.

  With no accounts there's no one to sign in as, so when the server starts without any it
  makes a one-time setup token and prints it to the log (at `notice`). Whoever can read the
  log, whoever runs the server, exchanges it for the first admin, from `/setup` or
  `POST /api/v1/setup`. After that the token is gone and setup is closed for good. That stops
  a stranger on the network from claiming a fresh server. `thalia.sh create-admin`
  (`Thalia.Release`) makes an admin without it.

  The token lives only in this process, so a restart before setup prints a new one. While one
  request uses it no other can (it's claimed until the admin is made or that fails), so two
  can't both make an admin. 10 wrong tokens within 15 minutes close setup until the oldest of
  them is 15 minutes old.

  **Validation follows thalia's sign-in rules, not calliope's spec**: the admin's username and
  password must pass `Thalia.Accounts.User.registration_changeset/3` (3-30 of `a-z 0-9 _`,
  passwords of 10 or more).
  """
  use GenServer

  import Ecto.Changeset, only: [put_change: 3]

  require Logger

  alias Thalia.Accounts.{Scope, User}
  alias Thalia.Apps
  alias Thalia.Apps.Client
  alias Thalia.Repo
  alias Thalia.Security

  @attempts 10
  @attempts_window_ms :timer.minutes(15)

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "Whether the server still needs its first admin: no accounts, and the token unused."
  @spec open?() :: boolean()
  def open?, do: not Repo.exists?(User) and GenServer.call(__MODULE__, :token?)

  @doc """
  Creates the first admin if `"token"` is the setup token. `attrs` also has `"username"` and
  `"password"`, and optionally `"client"`: an application to register along with the admin
  (`Thalia.Apps.create_client/2`'s attrs), made or not together with it. Errors:
  `:already_set_up`, `:wrong_token`, `:too_many_attempts`, or a changeset (the admin's or
  the client's), after which the token still works. `ip` is the client's address (an `:inet`
  tuple, nil without a request), for the audit log.
  """
  @spec create_admin(map(), :inet.ip_address() | nil) ::
          {:ok, %{admin: User.t(), client: Client.t() | nil}}
          | {:error, :wrong_token | :already_set_up | :too_many_attempts | Ecto.Changeset.t()}
  def create_admin(attrs, ip) do
    with :ok <- if(Repo.exists?(User), do: {:error, :already_set_up}, else: :ok),
         :ok <- GenServer.call(__MODULE__, {:claim, attrs["token"]}) do
      result =
        try do
          make(attrs, ip)
        catch
          # Released on a raise or exit too, so the token never stays claimed.
          kind, reason ->
            GenServer.call(__MODULE__, {:release, false})
            :erlang.raise(kind, reason, __STACKTRACE__)
        end

      GenServer.call(__MODULE__, {:release, match?({:ok, _}, result)})
      result
    end
  end

  defp make(attrs, ip) do
    Repo.transact(fn ->
      changeset = %User{} |> User.registration_changeset(attrs) |> put_change(:role, "admin")

      with {:ok, admin} <- Repo.insert(changeset),
           scope =
             if(ip,
               do: admin |> Scope.for_user() |> Scope.put_ip(ip),
               else: Scope.for_user(admin)
             ),
           {:ok, client} <- client(scope, attrs["client"]) do
        Security.record("setup", user: admin, by: scope)
        {:ok, %{admin: admin, client: client}}
      end
    end)
  end

  defp client(_scope, nil), do: {:ok, nil}
  defp client(scope, client), do: Apps.create_client(scope, client)

  # token: the setup token, nil once used or when there were accounts at start. claimed: a
  # request is using it. failures: when wrong tokens came, newest first (monotonic ms).
  @impl true
  def init(:ok) do
    token = if Repo.exists?(User), do: nil, else: announce()
    {:ok, %{token: token, claimed: false, failures: []}}
  end

  @impl true
  def handle_call(:token?, _from, state), do: {:reply, state.token != nil, state}

  def handle_call({:claim, presented}, _from, state) do
    now = System.monotonic_time(:millisecond)
    failures = Enum.filter(state.failures, &(now - &1 < @attempts_window_ms))
    state = %{state | failures: failures}

    cond do
      state.token == nil or state.claimed ->
        {:reply, {:error, :already_set_up}, state}

      length(failures) >= @attempts ->
        {:reply, {:error, :too_many_attempts}, state}

      is_binary(presented) and Plug.Crypto.secure_compare(presented, state.token) ->
        {:reply, :ok, %{state | claimed: true}}

      true ->
        {:reply, {:error, :wrong_token}, %{state | failures: [now | failures]}}
    end
  end

  def handle_call({:release, true}, _from, state) do
    Logger.info("Setup done: the first admin exists, and the setup token is gone")
    {:reply, :ok, %{state | token: nil, claimed: false}}
  end

  def handle_call({:release, false}, _from, state),
    do: {:reply, :ok, %{state | claimed: false}}

  defp announce do
    token = 32 |> :crypto.strong_rand_bytes() |> Base.url_encode64(padding: false)

    Logger.notice("""

    ============================================================================
     No accounts yet. Create the first admin with this one-time setup token:
       #{token}
     at /setup in a browser, or POST /api/v1/setup {"token", "username", "password"}
    ============================================================================\
    """)

    token
  end
end
