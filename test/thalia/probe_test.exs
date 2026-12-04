defmodule Thalia.ProbeTest do
  # Probes real files through the NIF and FFmpeg (fixtures from test/fixtures/media/make-fixtures.sh).
  use ExUnit.Case, async: true

  alias Thalia.Media.MediaStream
  alias Thalia.Probe

  @media Path.expand("../fixtures/media", __DIR__)

  defp probe!(name) do
    {:ok, result} = Probe.probe(Path.join(@media, name))
    result
  end

  test "a Matroska file with video, audio in two languages and forced subtitles" do
    assert %{container: "matroska,webm", duration_ms: 2021, streams: streams} =
             probe!("sample.mkv")

    assert [
             %MediaStream{type: :video, codec: "h264", width: 320, height: 180, bit_depth: 8},
             %MediaStream{
               type: :audio,
               language: "eng",
               title: "Stereo",
               channels: 2,
               default: true
             },
             %MediaStream{
               type: :audio,
               language: "jpn",
               codec: "ac3",
               channel_layout: "5.1(side)"
             },
             %MediaStream{type: :subtitle, codec: "subrip", language: "eng", forced: true}
           ] = streams
  end

  test "HDR10 and HLG come from the transfer characteristic" do
    assert [%MediaStream{dynamic_range: :hdr10, bit_depth: 10}] = probe!("hdr10.mkv").streams
    assert [%MediaStream{dynamic_range: :hlg, bit_depth: 10}] = probe!("hlg.mkv").streams
  end

  test "cover art is an attached picture" do
    assert [%MediaStream{type: :audio}, %MediaStream{type: :video, attached_pic: true}] =
             probe!("cover.flac").streams
  end

  test "WebVTT in Matroska (S_TEXT/WEBVTT, from the FFmpeg patch)" do
    assert [_video, %MediaStream{type: :subtitle, codec: "webvtt"}] = probe!("webvtt.mkv").streams
  end

  @tag :tmp_dir
  test "a PGS subtitle's canvas comes from its first picture, through the Cues", %{tmp_dir: dir} do
    # Two display sets on a 1920x1080 canvas, each a presentation composition segment and an
    # end segment, as a .sup file has them; muxed under a smaller video.
    sup = Path.join(dir, "subs.sup")
    movie = Path.join(dir, "movie.mkv")

    segment = fn pts, type, data ->
      <<"PG", pts::32, pts::32, type, byte_size(data)::16, data::binary>>
    end

    composition = <<1920::16, 1080::16, 0x10, 1::16, 0x80, 0, 0, 0>>

    File.write!(
      sup,
      for(
        s <- [2, 5],
        into: "",
        do: segment.(s * 90_000, 0x16, composition) <> segment.(s * 90_000, 0x80, "")
      )
    )

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y -f lavfi -i testsrc2=size=320x180:rate=24:duration=8) ++
          ["-i", sup] ++ ~w(-map 0 -map 1 -c:v libx264 -preset ultrafast -c:s copy) ++ [movie],
        60_000,
        nil,
        fn _line, acc -> acc end
      )

    assert {:ok, {1920, 1080}} = Probe.pgs_canvas(movie, 1)
    assert {:error, {:no_canvas, _}} = Probe.pgs_canvas(movie, 0)
  end

  test "a file that isn't media, and one that doesn't exist" do
    assert {:error, {:open_failed, _message}} = Probe.probe(Path.join(@media, "not-media.mkv"))

    assert {:error, {:open_failed, "No such file or directory"}} =
             Probe.probe(Path.join(@media, "missing.mkv"))
  end

  test "Dolby Vision falls back as its base layer says" do
    assert Probe.dynamic_range("smpte2084", %{dv_bl_signal_compatibility_id: 1}) ==
             :dolby_vision_hdr10

    assert Probe.dynamic_range("smpte2084", %{dv_bl_signal_compatibility_id: 0}) == :dolby_vision
    assert Probe.dynamic_range("bt709", %{dv_bl_signal_compatibility_id: 2}) == :dolby_vision_sdr

    assert Probe.dynamic_range("arib-std-b67", %{dv_bl_signal_compatibility_id: 4}) ==
             :dolby_vision_hlg

    assert Probe.dynamic_range("arib-std-b67", %{dv_bl_signal_compatibility_id: 9}) ==
             :dolby_vision_hlg
  end
end
