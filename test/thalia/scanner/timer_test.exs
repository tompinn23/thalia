defmodule Thalia.Scanner.TimerTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures

  alias Thalia.Accounts.Scope
  alias Thalia.Libraries
  alias Thalia.Libraries.Scan
  alias Thalia.Scanner.Timer

  @moduletag :tmp_dir

  defp library!(dir, attrs) do
    scope = Scope.for_user(admin_fixture())
    File.mkdir_p!(dir)
    attrs = Map.merge(%{"name" => "TV", "type" => "shows", "roots" => [dir]}, attrs)
    {:ok, library} = Libraries.create_library(scope, attrs)
    library
  end

  test "a library's timed scan is due one interval after its latest scan", %{tmp_dir: dir} do
    timed = library!(Path.join(dir, "timed"), %{"scan_interval_minutes" => 60})
    _untimed = library!(Path.join(dir, "untimed"), %{"name" => "Movies", "type" => "movies"})

    # Never scanned: an interval after it was added
    assert [%{library_id: id, next_scan_at: next}] = Timer.timers()
    assert id == timed.id
    assert next == DateTime.add(timed.created_at, 60, :minute)
    assert Timer.start_due_scans() == []

    queued_at = DateTime.add(DateTime.utc_now(), -61, :minute)

    Repo.insert!(%Scan{
      library_id: timed.id,
      status: :completed,
      queued_at: queued_at,
      finished_at: queued_at
    })

    assert [%{next_scan_at: next}] = Timer.timers()
    assert next == DateTime.add(queued_at, 60, :minute)

    # Due: started, once. Wait for it: its writes must not outlive this test's sandbox.
    Libraries.subscribe_scans()
    assert Timer.start_due_scans() == [timed.id]
    assert Timer.start_due_scans() == []
    library_id = timed.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 5_000

    # Counted from the scan it started
    assert [%{next_scan_at: next}] = Timer.timers()
    assert DateTime.compare(next, DateTime.add(DateTime.utc_now(), 59, :minute)) == :gt
  end
end
