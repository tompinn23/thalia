defmodule Thalia.Downloads.Download do
  @moduledoc """
  An offline copy of a movie or episode, made by the server in one of the
  `Thalia.Downloads.Profile` sizes. Renders as the API's `Download` schema.
  """

  @type t :: %__MODULE__{
          id: String.t(),
          item_id: integer(),
          file_id: integer(),
          profile: :high | :medium | :low,
          status: :queued | :running | :ready | :failed,
          progress: float(),
          size_bytes: non_neg_integer() | nil,
          error: String.t() | nil,
          url: String.t() | nil,
          type: :movie | :episode,
          title: String.t(),
          show_title: String.t() | nil,
          season_number: integer() | nil,
          episode_number: integer() | nil,
          created_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil
        }

  # id: a UUID. file_id: the file it's made from. progress: 0.0..1.0.
  # size_bytes, url: once :ready. error: once :failed. show_title: episodes only.
  defstruct id: nil,
            item_id: nil,
            file_id: nil,
            profile: :medium,
            status: :queued,
            progress: 0.0,
            size_bytes: nil,
            error: nil,
            url: nil,
            type: :movie,
            title: "",
            show_title: nil,
            season_number: nil,
            episode_number: nil,
            created_at: nil,
            updated_at: nil
end
