defmodule ThaliaWeb.API.DownloadJSON do
  @moduledoc "`Thalia.Downloads.Download` as the API's `Download`, and profiles as `DownloadProfile`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Downloads.{Download, Profile}

  def index(%{downloads: downloads} = assigns), do: Enum.map(downloads, &data(&1, assigns))
  def show(%{download: download} = assigns), do: data(download, assigns)
  def profiles(%{profiles: profiles}), do: Enum.map(profiles, &profile/1)

  def data(%Download{} = d, assigns \\ %{}) do
    %{
      id: d.id,
      itemId: d.item_id,
      fileId: d.file_id,
      type: enum(d.type),
      title: d.title,
      showTitle: d.show_title,
      seasonNumber: d.season_number,
      episodeNumber: d.episode_number,
      profile: enum(d.profile),
      audioStream: d.audio_stream,
      status: enum(d.status),
      progress: d.progress,
      sizeBytes: d.size_bytes,
      durationMs: d.duration_ms,
      mimeType: Download.mime_type(d),
      fileName: file_name(d),
      url: url(d, assigns[:token]),
      error: d.error,
      createdAt: datetime(d.created_at),
      updatedAt: datetime(d.updated_at),
      finishedAt: datetime(d.finished_at)
    }
  end

  # With a media token, when the request was made with a bearer token: an app's background
  # download then needs no Authorization header, which would expire before a long one ends.
  defp url(%Download{url: nil}, _token), do: nil
  defp url(%Download{url: url}, nil), do: url
  defp url(%Download{id: id, url: url}, token), do: url <> "?t=" <> token.(id)

  @doc "The name to save the download as: the item's, its size, and the extension."
  @spec file_name(Download.t()) :: String.t()
  def file_name(%Download{} = d) do
    name =
      case d do
        %{type: :episode, show_title: show} when is_binary(show) ->
          "#{show} - S#{pad(d.season_number)}E#{pad(d.episode_number)} - #{d.title}"

        _ ->
          d.title
      end

    profile = Profile.get(d.profile)
    size = if d.type == :audiobook, do: profile.book_label, else: profile.label

    name =
      "#{name} (#{size})"
      |> String.replace(~r{[/\\:*?"<>|\x00-\x1f]}, "_")
      |> String.trim()

    name <> Download.extension(d.type)
  end

  defp pad(nil), do: "00"
  defp pad(n), do: n |> Integer.to_string() |> String.pad_leading(2, "0")

  defp profile(%Profile{} = p) do
    %{
      id: enum(p.id),
      label: p.label,
      maxWidth: p.max_width,
      maxHeight: p.max_height,
      videoBitrate: p.video_bitrate,
      audioBitrate: p.audio_bitrate,
      bytesPerHour: p.bytes_per_hour,
      bookLabel: p.book_label,
      bookBitrate: p.book_bitrate,
      bookChannels: p.book_channels,
      bookBytesPerHour: p.book_bytes_per_hour
    }
  end
end
