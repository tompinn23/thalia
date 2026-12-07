defmodule Thalia.Downloads.Encoder do
  @moduledoc """
  The ffmpeg command that makes a download, and running it.

  A movie or episode: `Thalia.Playback.Decider` decides for a device that takes exactly what
  the profile allows (`device/1`), so a stream already inside the limits is copied and the
  rest encoded, with the GPU encoders, scaling and tone mapping `Thalia.Transcode.Plan` uses
  for streaming. The audio is the track asked for, else the one the user's preferences pick.
  The file's text subtitles go in as MP4 text tracks (`mov_text`), which iOS shows; picture
  subtitles can't, and are left out. Chapters are kept.

  An audiobook: its parts in order, joined into one AAC M4B with the book's chapters
  (`Thalia.Audiobooks.chapters/1`, so they match the API's book timeline), its cover and its
  tags. A book that is already one AAC file within the profile's bitrate is copied.
  """

  alias Thalia.{Audiobooks, FFmpeg, Transcode}
  alias Thalia.Downloads.{Download, Profile}
  alias Thalia.Media.{Device, Item, MediaFile, MediaStream, PlaybackRequest}
  alias Thalia.Metadata.Images
  alias Thalia.Playback.{Decider, Decision}
  alias Thalia.Transcode.{Capabilities, Plan}

  @typedoc """
  A prepared run: ffmpeg's arguments, the length of what it makes (for progress), the file it
  writes, and a line for the log.
  """
  @type job :: %{
          args: [String.t()],
          duration_ms: non_neg_integer() | nil,
          output: String.t(),
          describe: String.t()
        }

  # Text subtitle codecs ffmpeg converts to MP4's mov_text.
  @mov_text ~w(subrip ass ssa webvtt mov_text text)
  # A copied AAC book may be this much over the profile's bitrate.
  @copy_slack 1.25
  # The longest edge of the cover put in an M4B.
  @cover_size 1200
  # At least this long for ffmpeg, else this many times the length.
  @min_timeout_ms 3 * 60 * 60 * 1000
  @timeout_factor 6

  @doc """
  The device a download in `profile` is made for: an iPhone or iPad taking an MP4 within the
  profile's size and bitrate. H.264 SDR is encoded; `:high` also takes HEVC (SDR, HDR10, HLG)
  and Dolby Digital as they are.
  """
  @spec device(Profile.t()) :: Device.t()
  def device(%Profile{} = profile) do
    video = %{
      "maxWidth" => profile.max_width,
      "maxHeight" => profile.max_height,
      "maxBitrate" => profile.video_bitrate,
      "interlaced" => false
    }

    h264 =
      Map.merge(video, %{
        "profiles" => ["constrained baseline", "baseline", "main", "high"],
        "maxBitDepth" => 8,
        "maxLevel" => 51,
        "dynamicRange" => ["SDR"]
      })

    high = profile.id == :high

    codecs =
      %{"h264" => h264, "aac" => %{"maxChannels" => if(high, do: 6, else: 2)}}
      |> Map.merge(
        if high,
          do: %{
            "hevc" =>
              Map.merge(video, %{
                "profiles" => ["main", "main 10"],
                "maxBitDepth" => 10,
                "dynamicRange" => ["SDR", "HDR10", "HLG"]
              }),
            "ac3" => %{"maxChannels" => 6},
            "eac3" => %{"maxChannels" => 8}
          },
          else: %{}
      )

    %Device{
      name: "Download (#{profile.label})",
      codecs: codecs,
      direct_play: [],
      # The first codec the server encodes is what it encodes to: H.264, then AAC.
      streaming: %Device.Streaming{
        protocol: :hls,
        segments: [:fmp4],
        codecs: Enum.filter(~w(h264 hevc aac ac3 eac3), &Map.has_key?(codecs, &1))
      },
      subtitles: %Device.Subtitles{convert: false, burn: false}
    }
  end

  @doc """
  Prepares the run making `download` of `info` (`Thalia.Media.get_watch_info/2`) into
  `work_dir`, with the user's playback preferences. Writes the chapters file an audiobook
  needs there. `{:error, message}` when nothing in it can be downloaded.
  """
  @spec prepare(Download.t(), map(), Thalia.Preferences.playback(), String.t()) ::
          {:ok, job()} | {:error, String.t()}
  def prepare(%Download{} = download, %{item: %Item{type: :audiobook}} = info, _prefs, work_dir),
    do: book(download, info, work_dir)

  def prepare(%Download{} = download, %{item: %Item{}} = info, prefs, work_dir),
    do: video(download, info, prefs, work_dir)

  @doc """
  Runs a prepared job, calling `report` with the fraction done (0.0..1.0) at most once per
  percent. `{:error, message}` when ffmpeg fails.
  """
  @spec run(job(), (float() -> any())) :: :ok | {:error, String.t()}
  def run(%{args: args, duration_ms: duration} = _job, report) do
    timeout = max(@min_timeout_ms, (duration || 0) * @timeout_factor)

    case FFmpeg.run(args, timeout, -1, &progress(&1, &2, duration, report)) do
      {:ok, _percent} -> :ok
      {:error, message} -> {:error, message}
    end
  end

  defp progress("out_time_us=" <> value, last, duration, report)
       when is_integer(duration) and duration > 0 do
    with {us, _} <- Integer.parse(value),
         fraction = min(max(us / 1000 / duration, 0.0), 1.0),
         percent when percent > last <- floor(fraction * 100) do
      report.(fraction)
      percent
    else
      _ -> last
    end
  end

  defp progress(_line, last, _duration, _report), do: last

  ## Movies and episodes

  defp video(download, %{files: files} = info, prefs, work_dir) do
    profile = Profile.get(download.profile)

    request = %PlaybackRequest{
      device: device(profile),
      file_id: download.file_id,
      audio_stream: download.audio_stream,
      max_bitrate: profile.video_bitrate + profile.audio_bitrate
    }

    case Decider.decide(files, request, prefs, Transcode.capabilities()) do
      {:ok, %Decision{method: method} = decision} when method in [:remux, :transcode] ->
        file = Enum.find(files, &(&1.id == decision.file_id))
        output = Path.join(work_dir, "download.mp4")

        plan =
          file
          |> Plan.new(decision, nil, [0], 0, work_dir, Capabilities.get())
          |> cap_audio(profile)

        extra =
          audio_tags(file, plan.audio) ++ subtitles(file) ++ video_tags(info)

        {:ok,
         %{
           args: Plan.file_args(plan, extra, output),
           duration_ms: file.duration_ms,
           output: output,
           describe: "#{decision.method}: #{Plan.describe(plan)}"
         }}

      {:ok, %Decision{reasons: reasons}} ->
        {:error, "Nothing in it can be downloaded: #{Enum.join(reasons, "; ")}"}

      {:error, :not_found} ->
        {:error, "The file or track it was asked for is gone"}
    end
  end

  # Downloads take less for audio than streaming does: the profile's bitrate for stereo.
  defp cap_audio(%Plan{audio: %{bitrate: bitrate, channels: channels} = audio} = plan, profile)
       when bitrate > 0 do
    cap = div(profile.audio_bitrate * max(channels, 2), 2)
    %{plan | audio: %{audio | bitrate: min(bitrate, cap)}}
  end

  defp cap_audio(plan, _profile), do: plan

  defp audio_tags(_file, nil), do: []

  defp audio_tags(file, audio) do
    index = if match?({:copy, _}, audio), do: elem(audio, 1), else: audio.stream
    stream = Enum.find(file.streams, &(&1.stream_index == index))
    stream_tags("a:0", stream)
  end

  # Each text subtitle as a mov_text track, with its language, title and dispositions.
  defp subtitles(%MediaFile{streams: streams}) do
    streams
    |> Enum.filter(&(&1.type == :subtitle and not &1.external and &1.codec in @mov_text))
    |> Enum.with_index()
    |> Enum.flat_map(fn {%MediaStream{} = s, n} ->
      disposition =
        [s.default && "default", s.forced && "forced"] |> Enum.filter(& &1) |> Enum.join("+")

      ["-map", "0:#{s.stream_index}", "-c:s:#{n}", "mov_text"] ++
        ["-disposition:s:#{n}", if(disposition == "", do: "0", else: disposition)] ++
        stream_tags("s:#{n}", s)
    end)
  end

  defp stream_tags(_specifier, nil), do: []

  defp stream_tags(specifier, %MediaStream{} = s) do
    [language: s.language, title: s.title]
    |> Enum.filter(fn {_key, value} -> value not in [nil, ""] end)
    |> Enum.flat_map(fn {key, value} -> ["-metadata:s:#{specifier}", "#{key}=#{value}"] end)
  end

  # iTunes' tags, which the Files and TV apps show: media_type 9 is a movie, 10 an episode.
  defp video_tags(%{item: %Item{type: :episode} = item, show: show, season: season}) do
    tags(
      title: item.title,
      show: show && show.title,
      season_number: season && season.season_number,
      episode_sort: item.episode_number,
      date: item.year,
      description: item.overview,
      media_type: 10
    )
  end

  defp video_tags(%{item: %Item{} = item}) do
    tags(
      title: item.title,
      date: item.year,
      genre: Enum.join(item.genres || [], ", "),
      description: item.overview,
      media_type: 9
    )
  end

  defp tags(pairs) do
    pairs
    |> Enum.filter(fn {_key, value} -> value not in [nil, ""] end)
    |> Enum.flat_map(fn {key, value} -> ["-metadata", "#{key}=#{value}"] end)
  end

  ## Audiobooks

  defp book(download, %{item: item, files: files}, work_dir) do
    profile = Profile.get(download.profile)
    parts = Audiobooks.parts(files)

    case Enum.map(parts, &{&1, audio_stream(&1.file)}) do
      [] ->
        {:error, "The book has no files"}

      inputs ->
        if Enum.any?(inputs, fn {_part, stream} -> stream == nil end) do
          {:error, "A part of the book has no audio"}
        else
          chapters = Audiobooks.chapters(parts)
          meta = Path.join(work_dir, "chapters.txt")
          File.write!(meta, ffmetadata(chapters))
          output = Path.join(work_dir, "download.m4b")
          duration = Enum.sum(Enum.map(parts, &(&1.duration_ms || 0)))
          {audio, how} = book_audio(inputs, profile)
          meta_input = length(inputs)
          {cover_inputs, cover_output} = cover(item.id, meta_input + 1)

          args =
            ~w(-hide_banner -nostdin -nostats -loglevel warning -progress pipe:1 -y) ++
              Enum.flat_map(inputs, fn {part, _stream} -> ["-i", part.file.path] end) ++
              ["-f", "ffmetadata", "-i", meta] ++
              cover_inputs ++
              audio ++
              ["-map_metadata:g", "-1", "-map_chapters", Integer.to_string(meta_input)] ++
              cover_output ++
              book_tags(item) ++ ~w(-movflags +faststart -f mp4) ++ [output]

          {:ok,
           %{
             args: args,
             duration_ms: duration,
             output: output,
             describe: "#{length(inputs)} part(s) #{how}, #{length(chapters)} chapter(s)"
           }}
        end
    end
  end

  defp audio_stream(%MediaFile{streams: streams}) do
    audio = Enum.filter(streams, &(&1.type == :audio and not &1.external))
    Enum.find(audio, & &1.default) || List.first(audio)
  end

  # One AAC part within the bitrate is copied; anything else is joined and encoded.
  defp book_audio([{_part, %MediaStream{codec: "aac"} = s}], profile)
       when is_integer(s.bit_rate) and s.bit_rate <= profile.book_bitrate * @copy_slack and
              s.channels <= profile.book_channels do
    {["-map", "0:#{s.stream_index}", "-c:a", "copy"], "copied"}
  end

  defp book_audio(inputs, profile) do
    channels =
      inputs
      |> Enum.map(fn {_part, s} -> s.channels || 2 end)
      |> Enum.max()
      |> min(profile.book_channels)

    encode = [
      "-c:a",
      "aac",
      "-b:a",
      Integer.to_string(profile.book_bitrate),
      "-ac",
      Integer.to_string(channels)
    ]

    case inputs do
      [{_part, s}] ->
        {["-map", "0:#{s.stream_index}"] ++ encode, "encoded"}

      inputs ->
        labels =
          inputs
          |> Enum.with_index()
          |> Enum.map_join(fn {{_part, s}, n} -> "[#{n}:#{s.stream_index}]" end)

        {["-filter_complex", "#{labels}concat=n=#{length(inputs)}:v=0:a=1[a]", "-map", "[a]"] ++
           encode, "joined and encoded"}
    end
  end

  # The poster as an attached JPEG picture, when the book has one: {inputs, output options}.
  defp cover(item_id, input) do
    with {:ok, source} <- Images.source(item_id, "poster"),
         {:ok, path} <- Images.file(source) do
      {["-i", path],
       [
         "-map",
         "#{input}:v:0",
         "-c:v",
         "mjpeg",
         "-q:v",
         "3",
         # 4:2:0, which every decoder takes; ffmpeg keeps a 4:4:4 source's otherwise.
         "-pix_fmt:v:0",
         "yuvj420p",
         "-filter:v",
         "scale='min(#{@cover_size},iw)':'min(#{@cover_size},ih)':force_original_aspect_ratio=decrease",
         "-disposition:v:0",
         "attached_pic"
       ]}
    else
      _none -> {[], []}
    end
  end

  # iTunes' tags: media_type 2 is an audiobook.
  defp book_tags(%Item{} = item) do
    tags(
      title: item.title,
      album: item.title,
      artist: item.author,
      album_artist: item.author,
      composer: item.narrator,
      genre: Enum.join(item.genres || [], ", "),
      date: item.year,
      description: item.overview,
      media_type: 2
    )
  end

  # FFmpeg's metadata file, with the chapters on the book's timeline.
  defp ffmetadata(chapters) do
    body =
      Enum.map_join(chapters, fn c ->
        "[CHAPTER]\nTIMEBASE=1/1000\nSTART=#{c.start_ms}\nEND=#{c.end_ms}\ntitle=#{escape(c.title)}\n"
      end)

    ";FFMETADATA1\n" <> body
  end

  defp escape(nil), do: ""

  defp escape(value),
    do: String.replace(to_string(value), ["\\", "=", ";", "#", "\n"], &("\\" <> &1))
end
