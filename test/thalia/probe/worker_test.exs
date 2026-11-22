defmodule Thalia.Probe.WorkerTest do
  use ExUnit.Case, async: true

  alias Thalia.Probe.Worker

  @file_path Path.expand("../../fixtures/media/hlg.mkv", __DIR__)

  test "probes in a separate VM, and never loads the NIF in this one" do
    worker = start_supervised!({Worker, []})
    %{peer: peer} = :sys.get_state(worker)

    assert {:ok, %{streams: [%{codec: "hevc"}]}} = Worker.probe(worker, @file_path)
    assert :peer.call(peer, :os, :getpid, []) != :os.getpid()
    refute :code.is_loaded(Thalia.Probe.NIF)
  end

  @tag :capture_log
  test "a peer that dies between probes stops the worker" do
    worker = start_supervised!({Worker, []}, restart: :temporary)
    %{peer: peer} = :sys.get_state(worker)
    ref = Process.monitor(worker)

    :peer.stop(peer)

    assert_receive {:DOWN, ^ref, :process, ^worker, {:peer_exited, _reason}}
  end
end
