defmodule Thalia.Probe.Worker do
  @moduledoc """
  Runs `Thalia.Probe.NIF.probe/1` in a second Erlang VM (a `:peer`, a separate OS process), so
  a crash inside FFmpeg kills that VM instead of the app's.

  The peer talks to this process over its stdin/stdout (`connection: :standard_io`) and has no
  node name, so there is no Erlang distribution: no epmd, cookie or port.

  One probe at a time: `:peer.call/5` blocks this process until the peer answers, so callers
  wait in its mailbox. Run several workers to probe in parallel.

  When a probe fails this way, the peer is replaced and the caller gets:

    * `{:error, :probe_crashed}` - the peer died during the call. A segfault and any other
      exit look the same from here (the call exits with `:normal`).
    * `{:error, :probe_timeout}` - no answer within the timeout. The NIF would keep a dirty IO
      thread busy, so the peer is stopped rather than left running.

  A peer that dies between probes stops this worker, for its supervisor to restart.
  """
  use GenServer

  require Logger

  @timeout :timer.seconds(30)

  def start_link(opts) do
    GenServer.start_link(__MODULE__, :ok, opts)
  end

  @doc "FFmpeg's raw view of `path`, as `Thalia.Probe.NIF.probe/1` returns it, or why it failed."
  @spec probe(GenServer.server(), String.t()) ::
          {:ok, map()}
          | {:error, {:open_failed | :no_stream_info, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def probe(server, path) when is_binary(path) do
    # Longer than the peer call's own timeout, so this worker always replies first.
    GenServer.call(server, {:probe, path}, @timeout + :timer.seconds(5))
  end

  @impl true
  def init(:ok) do
    # The peer is linked: its exit arrives as a message rather than killing this process.
    Process.flag(:trap_exit, true)
    {:ok, %{peer: start_peer()}}
  end

  @impl true
  def handle_call({:probe, path}, _from, %{peer: peer} = state) do
    {:reply, :peer.call(peer, Thalia.Probe.NIF, :probe, [path], @timeout), state}
  catch
    :exit, {:normal, _call} ->
      Logger.warning("Probe peer died probing #{inspect(path)}, starting a new one")
      {:reply, {:error, :probe_crashed}, replace_peer(state)}

    :exit, {:timeout, _call} ->
      Logger.warning("Probe of #{inspect(path)} took over #{@timeout} ms, stopping its peer")
      :peer.stop(peer)
      {:reply, {:error, :probe_timeout}, replace_peer(state)}
  end

  @impl true
  def handle_info({:EXIT, peer, reason}, %{peer: peer} = state) do
    {:stop, {:peer_exited, reason}, state}
  end

  # The old peer's link is dropped first, so its exit message can't be mistaken for the new one's.
  defp replace_peer(%{peer: peer} = state) do
    Process.unlink(peer)

    receive do
      {:EXIT, ^peer, _reason} -> :ok
    after
      0 -> :ok
    end

    %{state | peer: start_peer()}
  end

  # The peer gets this VM's code path, so Thalia.Probe.NIF and its @on_load work there too.
  defp start_peer do
    {:ok, peer, _node} =
      :peer.start_link(%{
        connection: :standard_io,
        args: Enum.flat_map(:code.get_path(), &[~c"-pa", &1])
      })

    peer
  end
end
