defmodule ThaliaWeb.API.PlaybackJSON do
  @moduledoc "`Thalia.Media.Playback` as the spec's `PlaybackResponse`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Media.{Playback, SubtitleTrack}

  def show(%{playback: %Playback{} = playback}) do
    %{
      method: upcase_enum(playback.method),
      fileId: playback.file_id,
      url: playback.url,
      session: playback.session,
      audioStream: playback.audio_stream,
      subtitle: subtitle(playback.subtitle),
      reasons: playback.reasons
    }
  end

  defp subtitle(nil), do: nil

  defp subtitle(%SubtitleTrack{} = track) do
    %{
      streamIndex: track.stream_index,
      delivery: upcase_enum(track.delivery),
      format: enum(track.format),
      url: track.url,
      fonts: track.fonts
    }
  end
end
