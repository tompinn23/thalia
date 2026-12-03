defmodule Thalia.Server.SavedSetting do
  @moduledoc "An admin's value for one server setting (`Thalia.Server.Settings`), as text."
  use Ecto.Schema

  @type t :: %__MODULE__{key: String.t(), value: String.t(), updated_at: DateTime.t() | nil}

  @primary_key {:key, :string, autogenerate: false}
  schema "server_settings" do
    field :value, :string

    timestamps(type: :utc_datetime, inserted_at: false)
  end
end
