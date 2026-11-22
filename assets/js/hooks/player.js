// The player hook for ThaliaWeb.WatchLive.
//
// 1. Works out what this browser can play (codecs, containers, HLS) and sends
//    it to the server as "start". The server replies with how to play:
//    {method: "direct" | "remux" | "transcode", url, start_ms, subtitle_url}.
// 2. Plays the URL: a file directly, or an HLS playlist through the browser's
//    own HLS (Safari) or hls.js.
// 3. Reports progress every PROGRESS_MS while playing, on pause, and on leave,
//    and "ended" at the end so the server can move on to the next episode.
//
// This replaces calliope's 900-line Solid player with the browser's own
// controls. Things it left out, to add back as the backend grows: picking
// audio/subtitle tracks, ASS subtitles (JASSUB), trickplay thumbnails on the
// seek bar, skip intro/credits, and the stats panel.
import Hls from "../../vendor/hls.mjs"

const PROGRESS_MS = 10_000

const VIDEO = {
  h264: 'video/mp4; codecs="avc1.640028"',
  hevc: 'video/mp4; codecs="hvc1.1.6.L120.90"',
  av1: 'video/mp4; codecs="av01.0.08M.08"',
  vp9: 'video/webm; codecs="vp9"',
}
const AUDIO = {
  aac: 'audio/mp4; codecs="mp4a.40.2"',
  ac3: 'audio/mp4; codecs="ac-3"',
  eac3: 'audio/mp4; codecs="ec-3"',
  opus: 'audio/webm; codecs="opus"',
  flac: 'audio/mp4; codecs="flac"',
  mp3: "audio/mpeg",
}
const CONTAINERS = {mp4: "video/mp4", webm: "video/webm", mkv: "video/x-matroska"}

/** What this browser can play, by asking it. MSE is what hls.js plays through. */
function probe(video) {
  const mse = window.ManagedMediaSource || window.MediaSource
  const can = (type) => video.canPlayType(type) !== "" || !!mse?.isTypeSupported?.(type)
  const pick = (table) => Object.keys(table).filter((name) => can(table[name]))
  return {
    video: pick(VIDEO),
    audio: pick(AUDIO),
    containers: pick(CONTAINERS),
    hls: video.canPlayType("application/vnd.apple.mpegurl") !== "" || Hls.isSupported(),
  }
}

export default {
  mounted() {
    this.video = this.el.querySelector("video")
    const startMs = Number(this.el.dataset.startMs || 0)

    this.pushEvent("start", {device: probe(this.video)}, (reply) => {
      if (reply.url) this.play(reply, reply.start_ms ?? startMs)
    })

    this.report = (state) =>
      this.pushEvent("progress", {position_ms: Math.floor(this.video.currentTime * 1000), state})
    this.timer = setInterval(() => {
      if (!this.video.paused) this.report("playing")
    }, PROGRESS_MS)
    this.video.addEventListener("pause", () => this.report("paused"))
    this.video.addEventListener("ended", () => this.pushEvent("ended", {}))
  },

  play({url, method, subtitle_url}, startMs) {
    const video = this.video
    const start = () => {
      if (startMs > 0) video.currentTime = startMs / 1000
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
    if (this.video && this.video.currentTime > 0) this.report("stopped")
    this.hls?.destroy()
  },
}
