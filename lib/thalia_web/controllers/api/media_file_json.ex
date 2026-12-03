defmodule ThaliaWeb.API.MediaFileJSON do
  @moduledoc "`Thalia.Media.MediaFile` and its streams as the API's `MediaFile` and `MediaStream`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Media.{MediaFile, MediaStream}

  def index(%{files: files}), do: Enum.map(files, &data/1)

  def data(%MediaFile{} = file) do
    %{
      id: file.id,
      libraryId: file.library_id,
      path: file.path,
      sizeBytes: file.size_bytes,
      mtime: datetime(file.mtime),
      container: file.container,
      durationMs: file.duration_ms,
      bitRate: file.bit_rate,
      probeError: file.probe_error,
      probedAt: datetime(file.probed_at),
      addedAt: datetime(file.added_at),
      updatedAt: datetime(file.updated_at),
      streams: Enum.map(file.streams, &stream/1)
    }
  end

  defp stream(%MediaStream{} = s) do
    %{
      streamIndex: s.stream_index,
      type: enum(s.type),
      codec: s.codec,
      profile: s.profile,
      language: s.language,
      title: s.title,
      isDefault: s.default,
      isForced: s.forced,
      isAttachedPic: s.attached_pic,
      bitRate: s.bit_rate,
      width: s.width,
      height: s.height,
      frameRate: s.frame_rate,
      dynamicRange: upcase_enum(s.dynamic_range),
      bitDepth: s.bit_depth,
      channels: s.channels,
      channelLayout: s.channel_layout,
      sampleRate: s.sample_rate,
      level: s.level,
      fieldOrder: enum(s.field_order),
      isExternal: s.external,
      complexity: enum(s.complexity)
    }
  end
end
