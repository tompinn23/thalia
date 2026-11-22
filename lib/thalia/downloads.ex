defmodule Thalia.Downloads do
  @moduledoc """
  Offline copies: the server transcodes a movie or episode to a smaller file
  the user can save. See `Thalia.Downloads.Download` and
  `Thalia.Downloads.Profile`.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.

  When you implement this, broadcast changes over `Phoenix.PubSub` and have
  the downloads page subscribe, rather than polling.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Downloads.{Download, Profile}
  alias Thalia.Stub

  @doc "The sizes a download can be made in."
  @spec list_profiles(Scope.t()) :: [Profile.t()]
  def list_profiles(%Scope{} = _scope), do: Stub.reply([])

  @doc "The user's downloads, newest first."
  @spec list_downloads(Scope.t()) :: [Download.t()]
  def list_downloads(%Scope{} = _scope), do: Stub.reply([])

  @doc "Starts making a download of a movie or episode in a profile (`:high`, `:medium`, `:low`)."
  @spec request_download(Scope.t(), integer(), Profile.t() | atom()) ::
          {:ok, Download.t()} | {:error, :not_implemented | :not_found}
  def request_download(%Scope{} = _scope, _item_id, _profile), do: Stub.not_implemented()

  @doc "Cancels a download being made, or deletes a finished one."
  @spec delete_download(Scope.t(), String.t()) :: :ok | {:error, :not_implemented | :not_found}
  def delete_download(%Scope{} = _scope, _id), do: Stub.not_implemented()
end
