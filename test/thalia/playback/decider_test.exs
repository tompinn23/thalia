defmodule Thalia.Playback.DeciderTest do
  use ExUnit.Case, async: true

  alias Thalia.Media.{MediaFile, MediaStream, PlaybackRequest}
  alias Thalia.Playback.{Decider, Decision, Subtitle, Track}

  @no_prefs %{audio_languages: [], subtitle_languages: [], subtitle_mode: "off"}
  @no_encoders %{encoders: MapSet.new(), burns_text: false}
  @h264_aac %{encoders: MapSet.new(["h264", "aac"]), burns_text: false}

  # A browser: h264/aac/opus in mp4, HLS in fMP4, WebVTT subtitles.
  @browser %{
    "name" => "browser",
    "codecs" => %{
      "h264" => %{"profiles" => ["main", "high"], "maxLevel" => 52},
      "aac" => %{"maxChannels" => 6},
      "opus" => %{},
      "webvtt" => %{}
    },
    "direct_play" => [%{"container" => "mp4", "codecs" => ["h264", "aac", "opus"]}],
    "streaming" => %{"protocol" => "hls", "segments" => ["fmp4"], "codecs" => ["h264", "aac"]},
    "subtitles" => %{"convert" => true, "burn" => true}
  }

  defp request(params \\ %{}) do
    {:ok, request} = PlaybackRequest.new(Map.put_new(params, "device", @browser))
    request
  end

  defp file(id, container, path, streams) do
    %MediaFile{id: id, container: container, path: path, bit_rate: 8_000_000, streams: streams}
  end

  defp video(index, codec, extra \\ []),
    do:
      struct!(
        %MediaStream{stream_index: index, type: :video, codec: codec, profile: "High", level: 41},
        extra
      )

  defp audio(index, codec, extra \\ []),
    do: struct!(%MediaStream{stream_index: index, type: :audio, codec: codec, channels: 2}, extra)

  defp subtitle(index, codec, extra),
    do: struct!(%MediaStream{stream_index: index, type: :subtitle, codec: codec}, extra)

  @mp4 "mov,mp4,m4a,3gp,3g2,mj2"
  @mkv "matroska,webm"

  test "plays a file the device opens as stored directly" do
    mp4 = file(1, @mp4, "/m/a.mp4", [video(0, "h264"), audio(1, "aac")])

    assert {:ok,
            %Decision{
              method: :direct,
              file_id: 1,
              container: :mp4,
              video: %Track{stream_index: 0, codec: "h264", copy: true},
              audio: %Track{stream_index: 1, codec: "aac", copy: true},
              reasons: []
            }} = Decider.decide([mp4], request(), @no_prefs, @no_encoders)
  end

  test "remuxes playable streams in a container the device can't open" do
    mkv = file(1, @mkv, "/m/a.mkv", [video(0, "h264"), audio(1, "aac")])

    assert {:ok, %Decision{method: :remux, container: :fmp4, reasons: [reason]}} =
             Decider.decide([mkv], request(), @no_prefs, @no_encoders)

    assert reason == "mkv with h264 + aac is not a direct play option"
  end

  test "transcodes what the device can't decode, when the server can encode what it takes" do
    mkv = file(1, @mkv, "/m/a.mkv", [video(0, "hevc", profile: "Main 10"), audio(1, "eac3")])

    assert {:ok,
            %Decision{
              method: :transcode,
              video: %Track{codec: "h264", copy: false, target: %{"maxLevel" => 52}},
              audio: %Track{codec: "aac", copy: false, target: %{"maxChannels" => 6}},
              reasons: ["video hevc is not supported", "audio eac3 is not supported"]
            }} = Decider.decide([mkv], request(), @no_prefs, @h264_aac)

    assert {:ok, %Decision{method: :unplayable, reasons: reasons}} =
             Decider.decide([mkv], request(), @no_prefs, @no_encoders)

    assert "no video codec the device accepts that the server can encode" in reasons
  end

  test "picks the cheapest version, or the one asked for" do
    mkv = file(1, @mkv, "/m/a.mkv", [video(0, "h264"), audio(1, "aac")])
    mp4 = file(2, @mp4, "/m/a.mp4", [video(0, "h264"), audio(1, "aac")])

    assert {:ok, %Decision{method: :direct, file_id: 2}} =
             Decider.decide([mkv, mp4], request(), @no_prefs, @no_encoders)

    assert {:ok, %Decision{method: :remux, file_id: 1}} =
             Decider.decide([mkv, mp4], request(%{"file_id" => 1}), @no_prefs, @no_encoders)

    assert {:error, :not_found} =
             Decider.decide([mkv, mp4], request(%{"file_id" => 3}), @no_prefs, @no_encoders)

    assert {:error, :not_found} =
             Decider.decide([mp4], request(%{"audio_stream" => 0}), @no_prefs, @no_encoders)
  end

  test "picks tracks from the user's languages and subtitle mode" do
    mp4 =
      file(1, @mp4, "/m/a.mp4", [
        video(0, "h264"),
        audio(1, "aac", language: "eng", default: true),
        audio(2, "aac", language: "jpn", title: "Commentary"),
        audio(3, "aac", language: "jpn"),
        subtitle(4, "hdmv_pgs_subtitle", language: "eng"),
        subtitle(5, "subrip", language: "eng"),
        subtitle(6, "subrip", language: "eng", forced: true)
      ])

    # Japanese, not the commentary; the user understands it, so "foreign" shows
    # only forced subtitles, in their subtitle language.
    prefs = %{audio_languages: ["ja"], subtitle_languages: ["en"], subtitle_mode: "foreign"}

    assert {:ok, %Decision{audio: %Track{stream_index: 3}, subtitle: %Subtitle{stream_index: 6}}} =
             Decider.decide([mp4], request(), prefs, @no_encoders)

    # Japanese audio they don't understand: a full English track, text before
    # pictures, converted to WebVTT.
    prefs = %{prefs | audio_languages: ["eng"]}

    assert {:ok,
            %Decision{
              method: :direct,
              audio: %Track{stream_index: 3},
              subtitle: %Subtitle{stream_index: 5, delivery: :convert, codec: "webvtt"}
            }} = Decider.decide([mp4], request(%{"audio_stream" => 3}), prefs, @no_encoders)

    assert {:ok, %Decision{audio: %Track{stream_index: 1}, subtitle: %Subtitle{stream_index: 6}}} =
             Decider.decide([mp4], request(), prefs, @no_encoders)

    assert {:ok, %Decision{subtitle: nil}} =
             Decider.decide([mp4], request(%{"subtitle_stream" => -1}), prefs, @no_encoders)
  end

  test "burns picture subtitles in, which transcodes the video" do
    mp4 =
      file(1, @mp4, "/m/a.mp4", [
        video(0, "h264"),
        audio(1, "aac"),
        subtitle(2, "hdmv_pgs_subtitle", [])
      ])

    assert {:ok,
            %Decision{
              method: :transcode,
              video: %Track{codec: "h264", copy: false},
              audio: %Track{codec: "aac", copy: true},
              subtitle: %Subtitle{stream_index: 2, delivery: :burn}
            }} = Decider.decide([mp4], request(%{"subtitle_stream" => 2}), @no_prefs, @h264_aac)
  end
end
