defmodule Thalia.Segments do
  @moduledoc """
  Intros, credits and recaps (`Thalia.Segments.Segment`), where players show a skip button.
  Found in the background by `Thalia.Segments.Queue`, nightly.
  """

  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.Repo
  alias Thalia.Segments.Segment

  @doc "The file's segments, by start. Empty until it's been looked through."
  @spec list_for_file(Scope.t(), integer()) :: [Segment.t()]
  def list_for_file(%Scope{} = _scope, file_id) do
    Repo.all(from s in Segment, where: s.file_id == ^file_id, order_by: s.start_ms)
  end
end
