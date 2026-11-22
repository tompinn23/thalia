defmodule Thalia.Repo do
  use Ecto.Repo,
    otp_app: :thalia,
    adapter: Ecto.Adapters.SQLite3
end
