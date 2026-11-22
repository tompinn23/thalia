defmodule Thalia.Downloads do
  @moduledoc """
  Offline copies: the server transcodes a movie or episode to a smaller file
  the user can save.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.

  A profile is `%{id: "medium", label: "Medium (720p)", bytes_per_hour: 1_200_000_000}`.

  A download is a map:

      %{
        id: "d8f3…",
        item_id: 42,
        title: "The Long Goodbye",
        show_title: nil,
        profile: "medium",
        status: :queued | :running | :ready | :failed,
        progress: 0.4,          # 0..1 while running
        size_bytes: nil,
        error: nil,
        url: nil,               # where to save it from once :ready
        created_at: ~U[...]
      }

  When you implement this, broadcast changes over `Phoenix.PubSub` and have
  the downloads page subscribe, rather than polling.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @doc "The sizes a download can be made in."
  @spec list_profiles(Scope.t()) :: [map()]
  def list_profiles(%Scope{} = _scope), do: Stub.reply([])

  @doc "The user's downloads, newest first."
  @spec list_downloads(Scope.t()) :: [map()]
  def list_downloads(%Scope{} = _scope), do: Stub.reply([])

  @spec request_download(Scope.t(), integer(), String.t()) :: {:ok, map()} | {:error, term()}
  def request_download(%Scope{} = _scope, _item_id, _profile_id), do: Stub.not_implemented()

  @doc "Cancels a download being made, or deletes a finished one."
  @spec delete_download(Scope.t(), String.t()) :: :ok | {:error, term()}
  def delete_download(%Scope{} = _scope, _id), do: Stub.not_implemented()
end
