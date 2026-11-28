defmodule Thalia.Probe.WorkerTest do
  use ExUnit.Case, async: true

  alias Thalia.Probe.Worker

  @file_path Path.expand("../../fixtures/media/hlg.mkv", __DIR__)

  test "probes in a separate VM, and never loads the NIF in this one" do
    pool = start_supervised!({Worker, name: :probe_pool_test, pool_size: 2})

    assert {:ok, %{streams: [%{codec: "hevc"}]}} = Worker.probe(pool, @file_path)
    refute :code.is_loaded(Thalia.Probe.NIF)
  end

  test "probes run in parallel and share the pool" do
    pool = start_supervised!({Worker, name: :probe_pool_parallel, pool_size: 2})

    results =
      1..6
      |> Task.async_stream(fn _ -> Worker.probe(pool, @file_path) end, timeout: :infinity)
      |> Enum.map(fn {:ok, result} -> result end)

    assert Enum.all?(results, &match?({:ok, %{streams: [%{codec: "hevc"}]}}, &1))
  end
end
