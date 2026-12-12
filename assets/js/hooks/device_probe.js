const TYPES = {
  "Video": {
    "H.264": 'video/mp4; codecs="avc1.640028"',
    "HEVC": 'video/mp4; codecs="hvc1.1.6.L120.90"',
    "HEVC Main 10": 'video/mp4; codecs="hvc1.2.4.L153.B0"',
    "AV1": 'video/mp4; codecs="av01.0.08M.08"',
    "VP9": 'video/webm; codecs="vp9"',
  },
  "Audio": {
    "AAC": 'audio/mp4; codecs="mp4a.40.2"',
    "AC-3": 'audio/mp4; codecs="ac-3"',
    "E-AC-3": 'audio/mp4; codecs="ec-3"',
    "Opus": 'audio/webm; codecs="opus"',
    "FLAC": 'audio/mp4; codecs="flac"',
    "MP3": "audio/mpeg",
  },
  "Containers and streaming": {
    "MP4": "video/mp4",
    "WebM": "video/webm",
    "Matroska": "video/x-matroska",
    "HLS (native)": "application/vnd.apple.mpegurl",
  },
}
export default {
  mounted() {
    const video = document.createElement("video")
    const mse = window.ManagedMediaSource || window.MediaSource
    const can = (t) => video.canPlayType(t) !== "" || !!mse?.isTypeSupported?.(t)
    const report = Object.entries(TYPES).map(([group, types]) =>
      [group, Object.entries(types).map(([name, type]) => [name, can(type)])])
    report.push(["Browser", [["Media Source Extensions", !!mse]]])
    this.pushEvent("probed", {report})
  }
}
