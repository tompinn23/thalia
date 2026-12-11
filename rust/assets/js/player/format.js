// Labels for the player: times, sizes, languages, codecs and tracks. Streams are the API's
// MediaStream (camelCase), as GET /api/v1/items/:id/files gives them.

/** 75.4 -> "1:15", 4000 -> "1:06:40". */
export function formatTime(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0
  const s = Math.floor(seconds % 60)
  const m = Math.floor((seconds / 60) % 60)
  const h = Math.floor(seconds / 3600)
  const mm = h ? String(m).padStart(2, "0") : String(m)
  return `${h ? `${h}:` : ""}${mm}:${String(s).padStart(2, "0")}`
}

export function formatBytes(bytes) {
  if (bytes == null) return "—"
  const units = ["B", "KB", "MB", "GB", "TB"]
  let n = bytes
  let i = 0
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000
    i++
  }
  return `${n.toFixed(n >= 100 || i === 0 ? 0 : 1)} ${units[i]}`
}

export function formatBitrate(bps) {
  if (bps == null || !Number.isFinite(bps)) return "—"
  return bps >= 1_000_000 ? `${(bps / 1_000_000).toFixed(1)} Mb/s` : `${Math.round(bps / 1000)} kb/s`
}

// ISO 639-2/B codes (what most files are tagged with) to the /T codes Intl knows.
const BIBLIOGRAPHIC = {
  alb: "sqi", arm: "hye", baq: "eus", bur: "mya", chi: "zho", cze: "ces", dut: "nld", fre: "fra",
  geo: "kat", ger: "deu", gre: "ell", ice: "isl", mac: "mkd", mao: "mri", may: "msa", per: "fas",
  rum: "ron", slo: "slk", tib: "bod", wel: "cym",
}

const displayNames = new Intl.DisplayNames(undefined, {type: "language"})

/** "eng" -> "English", "ger" -> "German"; null/und -> undefined; a code Intl can't name stays a code. */
export function languageName(code) {
  if (!code || code === "und" || code === "zxx" || code === "mul") return undefined
  const normalized = BIBLIOGRAPHIC[code.toLowerCase()] ?? code.toLowerCase()
  // Intl throws a RangeError on a tag that isn't well-formed ("en_GB", "english").
  if (!/^[a-z]{2,3}(-[a-z0-9]{2,8})*$/i.test(normalized)) return code.toUpperCase()
  const name = displayNames.of(normalized)
  return name && name.toLowerCase() !== normalized ? name : code.toUpperCase()
}

const CODEC_NAMES = {
  h264: "H.264", hevc: "HEVC", av1: "AV1", vp9: "VP9", mpeg2video: "MPEG-2", mpeg4: "MPEG-4", vc1: "VC-1",
  aac: "AAC", ac3: "Dolby Digital", eac3: "Dolby Digital+", truehd: "TrueHD", dts: "DTS", flac: "FLAC",
  opus: "Opus", mp3: "MP3", vorbis: "Vorbis", pcm_s16le: "PCM", pcm_s24le: "PCM",
  subrip: "SRT", ass: "ASS", ssa: "SSA", webvtt: "WebVTT", mov_text: "MP4 text",
  hdmv_pgs_subtitle: "PGS", dvd_subtitle: "VobSub", dvb_subtitle: "DVB",
}

export const codecName = (codec) => (codec ? (CODEC_NAMES[codec] ?? codec.toUpperCase()) : "—")

/** Subtitle formats that are pictures: they can only be burned into a transcode. */
const IMAGE_SUBTITLES = new Set(["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"])

export const isImageSubtitle = (stream) => IMAGE_SUBTITLES.has(stream.codec ?? "")

/** "5.1(side)" -> "5.1", 2 -> "Stereo". */
export function channelsLabel(s) {
  if (s.channelLayout) {
    const layout = s.channelLayout.replace(/\(.*\)$/, "")
    return layout === "stereo" ? "Stereo" : layout === "mono" ? "Mono" : layout
  }
  if (s.channels === 1) return "Mono"
  if (s.channels === 2) return "Stereo"
  return s.channels ? `${s.channels} ch` : undefined
}

/** {label: "English", detail: "5.1 · Dolby Digital+"} (the title first when the file names the track). */
export function audioLabel(s) {
  const language = languageName(s.language)
  const title = s.title?.trim()
  const label = title || language || `Track ${s.streamIndex}`
  const detail = [title && language, channelsLabel(s), codecName(s.codec)].filter(Boolean).join(" · ")
  return {label, detail}
}

/** {label: "English (SDH)", detail: "Forced · PGS · burned in"}. */
export function subtitleLabel(s) {
  const language = languageName(s.language) ?? "Unknown language"
  const title = s.title?.trim()
  const label = title && title.toLowerCase() !== language.toLowerCase() ? `${language} (${title})` : language
  const detail = [s.isForced && "Forced", codecName(s.codec), isImageSubtitle(s) && "burned in"]
    .filter(Boolean)
    .join(" · ")
  return {label, detail}
}

/** A codec's limits as the server gets them: "Main 10 · ≤3840×2160 @60 · 10-bit · SDR, HDR10" / "≤6 ch". */
export function describeLimits(limits) {
  const parts = []
  if (limits.profiles?.length) parts.push(limits.profiles.at(-1).replace(/\b\w/g, (c) => c.toUpperCase()))
  if (limits.maxWidth && limits.maxHeight) {
    parts.push(`≤${limits.maxWidth}×${limits.maxHeight}${limits.maxFrameRate ? ` @${limits.maxFrameRate}` : ""}`)
  }
  if (limits.maxBitDepth) parts.push(`${limits.maxBitDepth}-bit`)
  if (limits.dynamicRange?.length) {
    parts.push(limits.dynamicRange.map((r) => r.replace("DOLBY_VISION", "DV").replace(/_/g, " ")).join(", "))
  }
  if (limits.maxChannels) parts.push(`≤${limits.maxChannels} ch`)
  return parts.join(" · ") || "no limits"
}

/** "3840×2160 · 23.98 fps · HDR10 · 10-bit". */
export function videoLabel(s) {
  const parts = []
  if (s.width && s.height) parts.push(`${s.width}×${s.height}`)
  if (s.frameRate) parts.push(`${Math.round(s.frameRate * 100) / 100} fps`)
  if (s.dynamicRange) parts.push(s.dynamicRange.replace(/_/g, " ").replace("DOLBY VISION", "Dolby Vision"))
  if (s.bitDepth) parts.push(`${s.bitDepth}-bit`)
  return parts.join(" · ")
}
