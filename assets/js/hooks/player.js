// The player hook for ThaliaWeb.WatchLive.
//
// 1. Works out what this browser can play and sends it to the server as
//    "start": a playback request whose `device` has the shape of calliope's
//    API `Device` schema (see Thalia.Media.Device), with snake_case keys:
//      {name, codecs: {h264: {}, ...}, direct_play: [{container, codecs}],
//       streaming: {protocol: "hls", segments, codecs}, subtitles: {convert, burn}}
//    The server replies with how to play: {method, url, start_ms, subtitle_url}.
// 2. Plays the URL: a file directly, or an HLS playlist through the browser's
//    own HLS (Safari) or hls.js.
// 3. Reports progress every PROGRESS_MS while playing, on pause, and on leave,
//    and "ended" at the end so the server can move on to the next episode.
//
// This replaces calliope's 900-line Solid player with the browser's own
// controls. Left out, to add back as the backend grows: picking audio and
// subtitle tracks, ASS subtitles (JASSUB), trickplay thumbnails on the seek
// bar, skip intro/credits, the stats panel, and codec limits (profiles,
// levels, HDR) in `codecs`, which calliope's own probe measured.
import Hls from "../../vendor/hls.mjs"

const PROGRESS_MS = 10_000

// FFmpeg codec name -> a MIME type to ask the browser about, per container.
const MP4 = {
  h264: 'video/mp4; codecs="avc1.640028"',
  hevc: 'video/mp4; codecs="hvc1.1.6.L120.90"',
  av1: 'video/mp4; codecs="av01.0.08M.08"',
  aac: 'audio/mp4; codecs="mp4a.40.2"',
  ac3: 'audio/mp4; codecs="ac-3"',
  eac3: 'audio/mp4; codecs="ec-3"',
  flac: 'audio/mp4; codecs="flac"',
  opus: 'audio/mp4; codecs="opus"',
  mp3: 'audio/mp4; codecs="mp4a.6B"',
}
const WEBM = {
  vp9: 'video/webm; codecs="vp9"',
  av1: 'video/webm; codecs="av01.0.08M.08"',
  opus: 'audio/webm; codecs="opus"',
  vorbis: 'audio/webm; codecs="vorbis"',
}
const MKV = {
  h264: 'video/x-matroska; codecs="avc1.640028"',
  hevc: 'video/x-matroska; codecs="hvc1.1.6.L120.90"',
  aac: 'video/x-matroska; codecs="mp4a.40.2"',
  opus: 'video/x-matroska; codecs="opus"',
}

/** What this browser can play. MSE is what hls.js plays through. */
function probe(video) {
  const mse = window.ManagedMediaSource || window.MediaSource
  const plays = (type) => video.canPlayType(type) !== ""
  const supported = (table, test) => Object.keys(table).filter((codec) => test(table[codec]))

  // Plain files: what <video> opens itself.
  const direct_play = [
    {container: "mp4", codecs: supported(MP4, plays)},
    {container: "webm", codecs: supported(WEBM, plays)},
    {container: "mkv", codecs: supported(MKV, plays)},
  ].filter((option) => option.codecs.length > 0)

  // HLS: fMP4 segments, through native HLS or hls.js (MSE).
  const nativeHls = plays("application/vnd.apple.mpegurl")
  const hlsCodecs = supported(MP4, (type) => plays(type) || !!mse?.isTypeSupported?.(type))
  const streaming =
    nativeHls || Hls.isSupported()
      ? {protocol: "hls", segments: ["fmp4", "ts"], codecs: hlsCodecs}
      : null

  // Every codec listed anywhere, no limits; plus WebVTT, which <track> renders.
  const names = new Set([...direct_play.flatMap((o) => o.codecs), ...hlsCodecs, "webvtt"])
  const codecs = Object.fromEntries([...names].map((name) => [name, {}]))

  return {
    name: navigator.userAgentData?.brands?.at(-1)?.brand ?? "Browser",
    codecs,
    direct_play,
    streaming,
    subtitles: {convert: true, burn: true},
  }
}

export default {
  mounted() {
    this.video = this.el.querySelector("video")
    const startMs = Number(this.el.dataset.startMs || 0)

    this.pushEvent("start", {device: probe(this.video), start_ms: startMs}, (reply) => {
      if (reply.url) this.play(reply)
    })

    this.report = () =>
      this.pushEvent("progress", {position_ms: Math.floor(this.video.currentTime * 1000)})
    this.timer = setInterval(() => {
      if (!this.video.paused) this.report()
    }, PROGRESS_MS)
    this.video.addEventListener("pause", () => this.report())
    this.video.addEventListener("ended", () => this.pushEvent("ended", {}))
  },

  play({url, method, start_ms, subtitle_url}) {
    const video = this.video
    const start = () => {
      // A direct-played file starts at 0; HLS playlists cover the whole item
      // too, so seeking works the same either way.
      if (start_ms > 0) video.currentTime = start_ms / 1000
      video.play().catch(() => {}) // autoplay can be refused; the controls are there
    }

    if (subtitle_url) {
      const track = document.createElement("track")
      Object.assign(track, {kind: "subtitles", src: subtitle_url, default: true})
      video.appendChild(track)
    }

    const isHls = method !== "direct"
    if (isHls && !video.canPlayType("application/vnd.apple.mpegurl") && Hls.isSupported()) {
      this.hls = new Hls()
      this.hls.loadSource(url)
      this.hls.attachMedia(video)
      this.hls.on(Hls.Events.MANIFEST_PARSED, start)
    } else {
      video.src = url
      video.addEventListener("loadedmetadata", start, {once: true})
    }
  },

  destroyed() {
    clearInterval(this.timer)
    // The LiveView is going away, but the socket may still be up (live navigation).
    if (this.video && this.video.currentTime > 0) this.report()
    this.hls?.destroy()
  },
}
