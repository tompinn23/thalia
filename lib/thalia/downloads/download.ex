defmodule Thalia.Downloads.Download do
  @moduledoc """
  An offline copy of a movie, episode or audiobook, made by the server in one of the
  `Thalia.Downloads.Profile` sizes. Renders as the API's `Download` schema.

  `status` goes `:queued` → `:running` → `:ready` (or `:failed`, with `error`). `progress`
  is 0.0..1.0 while running. `path` is the finished file, under `<data_dir>/downloads`;
  `size_bytes` and `duration_ms` are known once ready. `file_id` is the file it's made from:
  an audiobook's first part. `audio_stream` is the audio track asked for, nil for the user's
  preferred one.

  The virtual fields describe the item, for lists: filled in by `Thalia.Downloads`.
  """
  use Ecto.Schema

  @type status :: :queued | :running | :ready | :failed

  @type t :: %__MODULE__{
          id: String.t() | nil,
          user_id: integer() | nil,
          item_id: integer() | nil,
          file_id: integer() | nil,
          profile: Thalia.Downloads.Profile.id(),
          audio_stream: non_neg_integer() | nil,
          status: status(),
          progress: float(),
          size_bytes: non_neg_integer() | nil,
          duration_ms: non_neg_integer() | nil,
          error: String.t() | nil,
          path: String.t() | nil,
          started_at: DateTime.t() | nil,
          finished_at: DateTime.t() | nil,
          type: :movie | :episode | :audiobook | nil,
          title: String.t(),
          show_title: String.t() | nil,
          season_number: integer() | nil,
          episode_number: integer() | nil,
          url: String.t() | nil,
          created_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil
        }

  @primary_key {:id, :binary_id, autogenerate: true}
  schema "downloads" do
    field :user_id, :integer
    field :item_id, :integer
    field :file_id, :integer
    field :profile, Ecto.Enum, values: [:high, :medium, :low]
    field :audio_stream, :integer
    field :status, Ecto.Enum, values: [:queued, :running, :ready, :failed], default: :queued
    field :progress, :float, default: 0.0
    field :size_bytes, :integer
    field :duration_ms, :integer
    field :error, :string
    field :path, :string
    field :started_at, :utc_datetime
    field :finished_at, :utc_datetime

    field :type, Ecto.Enum, values: [:movie, :episode, :audiobook], virtual: true
    field :title, :string, virtual: true, default: ""
    field :show_title, :string, virtual: true
    field :season_number, :integer, virtual: true
    field :episode_number, :integer, virtual: true
    field :url, :string, virtual: true

    timestamps(type: :utc_datetime, inserted_at: :created_at)
  end

  @doc "The file's MIME type: `audio/mp4` for an audiobook's M4B, else `video/mp4`."
  @spec mime_type(t()) :: String.t()
  def mime_type(%__MODULE__{type: :audiobook}), do: "audio/mp4"
  def mime_type(%__MODULE__{}), do: "video/mp4"

  @doc "The file's extension, with its dot."
  @spec extension(:movie | :episode | :audiobook | nil) :: String.t()
  def extension(:audiobook), do: ".m4b"
  def extension(_type), do: ".mp4"
end
