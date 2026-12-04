defmodule Thalia.Probe.Worker do
  @moduledoc """
  A pool of second Erlang VMs (`:peer`s, each a separate OS process) that run
  `Thalia.Probe.NIF.probe/1`, so a crash inside FFmpeg kills a peer instead of the app's VM.

  Each peer talks to the pool over its stdin/stdout (`connection: :standard_io`) and has no node
  name, so there is no Erlang distribution: no epmd, cookie or port.

  Built on `NimblePool`. A caller checks a peer out and makes the `:peer.call/5` in its own
  process, so up to `:pool_size` probes (default: one per scheduler) run at once and the rest
  wait for a free peer. Peers are started lazily, on first use.

  When a probe fails, its peer is removed from the pool and replaced on demand, and the caller
  gets:

    * `{:error, :probe_crashed}` - the peer died during the call. A segfault and any other
      exit look the same from here (the call exits with `:normal`).
    * `{:error, :probe_timeout}` - no answer within the timeout. The NIF would keep a dirty IO
      thread busy, so the peer is stopped rather than left running.

  A peer that dies while idle is dropped from the pool and replaced the same way.
  """
  @behaviour NimblePool

  require Logger

  @timeout :timer.seconds(30)
  # A keyframe read goes through the whole file: minutes for a large one on a slow disk.
  @keyframes_timeout :timer.minutes(10)

  @doc """
  Child spec options: `:name` (required) and `:pool_size`.
  """
  def child_spec(opts) do
    %{id: Keyword.get(opts, :name, __MODULE__), start: {__MODULE__, :start_link, [opts]}}
  end

  def start_link(opts) do
    {pool_size, opts} = Keyword.pop(opts, :pool_size, System.schedulers_online())

    NimblePool.start_link(
      [worker: {__MODULE__, :ok}, pool_size: pool_size, lazy: true, worker_idle_timeout: 5_000] ++
        opts
    )
  end

  @doc "FFmpeg's raw view of `path`, as `Thalia.Probe.NIF.probe/1` returns it, or why it failed."
  @spec probe(NimblePool.pool(), String.t()) ::
          {:ok, map()}
          | {:error, {:open_failed | :no_stream_info, String.t(), String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def probe(pool, path) when is_binary(path) do
    # No limit on waiting for a free peer: every probe holding one is bounded by its timeout.
    NimblePool.checkout!(
      pool,
      :probe,
      fn _from, peer -> run(peer, :probe, [path], @timeout) end,
      :infinity
    )
  end

  @doc """
  A stream's keyframes, as `Thalia.Probe.NIF.keyframes/2` returns them, or why it failed. It
  reads the whole file, so it may take up to `@keyframes_timeout`.
  """
  @spec keyframes(NimblePool.pool(), String.t(), non_neg_integer()) ::
          {:ok, map()}
          | {:error, {:open_failed | :no_stream_info | :read_failed, String.t(), String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def keyframes(pool, path, stream_index) when is_binary(path) and is_integer(stream_index) do
    NimblePool.checkout!(
      pool,
      :probe,
      fn _from, peer -> run(peer, :keyframes, [path, stream_index], @keyframes_timeout) end,
      :infinity
    )
  end

  @doc """
  A stream's keyframes from the container's index, as `Thalia.Probe.NIF.index_keyframes/2`
  returns them, or why it failed. Reads only the headers and the index.
  """
  @spec index_keyframes(NimblePool.pool(), String.t(), non_neg_integer()) ::
          {:ok, map()}
          | {:error, {:open_failed | :no_stream_info | :no_index, String.t(), String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def index_keyframes(pool, path, stream_index)
      when is_binary(path) and is_integer(stream_index) do
    NimblePool.checkout!(
      pool,
      :probe,
      fn _from, peer -> run(peer, :index_keyframes, [path, stream_index], @timeout) end,
      :infinity
    )
  end

  @doc """
  A stream's first packet, as `Thalia.Probe.NIF.first_packet/2` returns it, or why it failed.
  Reads the headers, the index, and from the stream's first entry in it.
  """
  @spec first_packet(NimblePool.pool(), String.t(), non_neg_integer()) ::
          {:ok, map()}
          | {:error,
             {:open_failed | :no_index | :no_packet | :read_failed, String.t(), String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def first_packet(pool, path, stream_index) when is_binary(path) and is_integer(stream_index) do
    NimblePool.checkout!(
      pool,
      :probe,
      fn _from, peer -> run(peer, :first_packet, [path, stream_index], @timeout) end,
      :infinity
    )
  end

  # Returns {result, client_state}; the client state tells handle_checkin/4 whether to keep the peer.
  defp run(peer, function, [path | _] = args, timeout) do
    {:peer.call(peer, Thalia.Probe.NIF, function, args, timeout), :ok}
  catch
    :exit, {:normal, _call} ->
      Logger.warning("Probe peer died in #{function} of #{inspect(path)}, starting a new one")
      {{:error, :probe_crashed}, {:remove, :probe_crashed}}

    :exit, {:timeout, _call} ->
      Logger.warning("#{function} of #{inspect(path)} took over #{timeout} ms, stopping its peer")

      {{:error, :probe_timeout}, {:remove, :probe_timeout}}
  end

  @impl NimblePool
  def init_pool(:ok), do: {:ok, :ok}

  # The peer is linked to the pool: its exit arrives as a message (NimblePool traps exits).
  # The peer gets this VM's code path, so Thalia.Probe.NIF and its @on_load work there too.
  @impl NimblePool
  def init_worker(:ok = pool_state) do
    {:ok, peer, _node} =
      :peer.start_link(%{
        exec: String.to_charlist(erl()),
        connection: :standard_io,
        args:
          boot() ++
            [
              ~c"+S",
              ~c"1",
              ~c"+SDcpu",
              ~c"1",
              ~c"+SDio",
              ~c"1",
              ~c"+sbwt",
              ~c"none",
              ~c"+sbwtdcpu",
              ~c"none",
              ~c"+sbwtdio",
              ~c"none"
            ] ++
            Enum.flat_map(:code.get_path(), &[~c"-pa", &1])
      })

    {:ok, peer, pool_state}
  end

  # This VM's own erl: ERTS's, which an OTP install and a release (which has no bin/erl of its
  # own) both have.
  defp erl do
    name = if match?({:win32, _}, :os.type()), do: "erl.exe", else: "erl"
    Path.join([:code.root_dir(), "erts-#{:erlang.system_info(:version)}", "bin", name])
  end

  # A release has no bin/start.boot for erl to default to: boot its start_clean (kernel and
  # stdlib), whose paths are under $RELEASE_LIB, and -pa adds the rest. An OTP install boots
  # its own start.
  defp boot do
    case {System.get_env("RELEASE_ROOT"), System.get_env("RELEASE_VSN")} do
      {root, vsn} when is_binary(root) and is_binary(vsn) ->
        [
          ~c"-boot",
          String.to_charlist(Path.join([root, "releases", vsn, "start_clean"])),
          ~c"-boot_var",
          ~c"RELEASE_LIB",
          String.to_charlist(Path.join(root, "lib"))
        ]

      _not_a_release ->
        []
    end
  end

  @impl NimblePool
  def handle_checkout(:probe, _from, peer, pool_state) do
    {:ok, peer, peer, pool_state}
  end

  @impl NimblePool
  def handle_checkin(:ok, _from, peer, pool_state), do: {:ok, peer, pool_state}

  def handle_checkin({:remove, reason}, _from, _peer, pool_state),
    do: {:remove, reason, pool_state}

  @impl NimblePool
  def handle_info({:EXIT, peer, reason}, peer) do
    Logger.warning("Idle probe peer exited: #{inspect(reason)}")
    {:remove, {:peer_exited, reason}}
  end

  def handle_info(_message, peer), do: {:ok, peer}

  @impl NimblePool
  def handle_ping(_peer, _pool_state), do: {:remove, :idle}

  @impl NimblePool
  def terminate_worker(_reason, peer, pool_state) do
    # Unlink first, so the exit of a peer being stopped isn't taken for a crash.
    Process.unlink(peer)

    try do
      :peer.stop(peer)
    catch
      # Already dead.
      :exit, _reason -> :ok
    end

    {:ok, pool_state}
  end
end
