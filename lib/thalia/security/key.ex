defmodule Thalia.Security.Key do
  @moduledoc """
  A signing key. Renders as the API's `KeyInfo` schema.

  A key is published at `created_at`, signs from `activates_at`, and verifies
  until `retired_at` (nil while current). Whether it's signing, pending,
  retiring or retired follows from those times: see `state/2`.
  """

  @type t :: %__MODULE__{
          kid: String.t(),
          use: :access_token | :media_url,
          created_at: DateTime.t() | nil,
          activates_at: DateTime.t() | nil,
          retired_at: DateTime.t() | nil
        }

  defstruct kid: "", use: :access_token, created_at: nil, activates_at: nil, retired_at: nil

  @doc "Where a key is in its life, worked out from its times."
  @spec state(t(), DateTime.t()) :: :signing | :pending | :retiring | :retired
  def state(%__MODULE__{} = key, now \\ DateTime.utc_now()) do
    cond do
      key.retired_at && DateTime.compare(key.retired_at, now) != :gt -> :retired
      key.retired_at -> :retiring
      key.activates_at && DateTime.compare(key.activates_at, now) == :gt -> :pending
      true -> :signing
    end
  end
end
