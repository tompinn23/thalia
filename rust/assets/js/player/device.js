// Describes this browser to the server (the playback request's `device`, the API's Device), from
// probes of what it really decodes:
//
// 1. codec strings (canPlayType / MediaSource.isTypeSupported): does a codec exist on each path?
// 2. navigator.mediaCapabilities.decodingInfo: up to what size and frame rate, smoothly; HDR?
//
// Results are cached per browser in localStorage; the HDR screen check runs every time. Limits
// that playback still runs into (7.1 AAC, which Chromium's MSE refuses though "mp4a.40.2"
// passes) are learned from the failure and applied too. The server is strict, so a wrong "no"
// costs a transcode and a wrong "yes" a broken stream: every limit errs towards the transcode.
import Hls from "../../vendor/hls.mjs"
import {canRenderSubtitles} from "./subtitles"

const KEY = "thalia.deviceProbe"
/** Bump when the probes change, so results from older code are thrown away. */
const PROBE_VERSION = 1
const MAX_AGE_MS = 7 * 24 * 60 * 60 * 1000

// ---------------------------------------------------------------- tier 1: codec strings

/** Per codec, from the most to the least demanding variant. */
const VIDEO = {
  h264: [
    {container: "video/mp4", codecs: "avc1.640034", limits: {profiles: ["constrained baseline", "baseline", "main", "high"], maxLevel: 52, maxBitDepth: 8}},
    {container: "video/mp4", codecs: "avc1.640033", limits: {profiles: ["constrained baseline", "baseline", "main", "high"], maxLevel: 51, maxBitDepth: 8}},
    {container: "video/mp4", codecs: "avc1.64002a", limits: {profiles: ["constrained baseline", "baseline", "main", "high"], maxLevel: 42, maxBitDepth: 8}},
    {container: "video/mp4", codecs: "avc1.42e01e", limits: {profiles: ["constrained baseline", "baseline"], maxLevel: 30, maxBitDepth: 8}},
  ],
  hevc: [
    {container: "video/mp4", codecs: "hvc1.2.4.L153.B0", limits: {profiles: ["main", "main 10"], maxLevel: 153, maxBitDepth: 10}},
    {container: "video/mp4", codecs: "hvc1.1.6.L153.B0", limits: {profiles: ["main"], maxLevel: 153, maxBitDepth: 8}},
    {container: "video/mp4", codecs: "hvc1.1.6.L123.B0", limits: {profiles: ["main"], maxLevel: 123, maxBitDepth: 8}},
  ],
  av1: [
    {container: "video/mp4", codecs: "av01.0.13M.10", limits: {maxLevel: 13, maxBitDepth: 10}},
    {container: "video/mp4", codecs: "av01.0.08M.08", limits: {maxLevel: 8, maxBitDepth: 8}},
  ],
  vp9: [
    {container: "video/webm", codecs: "vp09.02.51.10", limits: {maxBitDepth: 10}},
    {container: "video/webm", codecs: "vp09.00.51.08", limits: {maxBitDepth: 8}},
  ],
}

const AUDIO = {
  aac: {mp4: "mp4a.40.2"},
  mp3: {mp4: "mp4a.6B"},
  opus: {mp4: "opus", webm: "opus"},
  flac: {mp4: "flac"},
  ac3: {mp4: "ac-3"},
  eac3: {mp4: "ec-3"},
  vorbis: {webm: "vorbis"},
}

// Profile 5 has no fallback layer, so it needs real Dolby Vision; profile 8 shares one string.
const DOLBY_VISION = {
  profile5: 'video/mp4; codecs="dvh1.05.06"',
  profile8: 'video/mp4; codecs="dvh1.08.06"',
}

function paths() {
  const video = document.createElement("video")
  const mse = window.ManagedMediaSource ?? window.MediaSource
  const file = (mime) => video.canPlayType(mime) !== ""
  const segments = (mime) => !!mse && mse.isTypeSupported(mime)
  return {file, segments, hlsJs: Hls.isSupported(), nativeHls: file("application/vnd.apple.mpegurl")}
}

const firstVariant = (probe, codec) => VIDEO[codec].find((v) => probe(`${v.container}; codecs="${v.codecs}"`))

// ---------------------------------------------------------------- tier 2: mediaCapabilities

const SIZES = [
  {width: 3840, height: 2160, bitrate: 40_000_000},
  {width: 1920, height: 1080, bitrate: 15_000_000},
  {width: 1280, height: 720, bitrate: 6_000_000},
]

const hasMediaCapabilities = () => !!navigator.mediaCapabilities?.decodingInfo

/** Undefined for a configuration this browser can't parse (it rejects the query). */
async function ask(type, video) {
  try {
    const info = await navigator.mediaCapabilities.decodingInfo({type, video})
    return {supported: info.supported, smooth: info.smooth}
  } catch (err) {
    if (err instanceof TypeError) return undefined
    throw err
  }
}

/**
 * The largest size this codec decodes smoothly at film frame rates, and whether it keeps up at
 * 60 fps there. "Supported but not smooth" is a 4K stream decoded in software at a few frames a
 * second, worse than a transcode.
 */
async function sizeLimits(type, contentType) {
  if (!hasMediaCapabilities()) return undefined
  const at = (size, framerate) => ask(type, {contentType, ...size, framerate})
  const answers = await Promise.all(SIZES.map(async (size) => ({size, film: await at(size, 24), fast: await at(size, 60)})))
  if (answers.every((a) => !a.film)) return undefined

  const smooth = answers.find((a) => a.film?.supported && a.film.smooth)
  // Supported but nowhere smooth: still allow up to 1080p rather than nothing.
  const chosen = smooth ?? answers.find((a) => a.size.height <= 1080 && a.film?.supported)
  if (!chosen) return {maxWidth: 0, maxHeight: 0, maxFrameRate: 0}
  return {
    maxWidth: chosen.size.width,
    maxHeight: chosen.size.height,
    maxFrameRate: chosen.fast?.supported && chosen.fast.smooth ? 60 : 30,
  }
}

async function hdrDecoding(type, contentType) {
  if (!hasMediaCapabilities()) return {hdr10: false, hlg: false}
  const base = {contentType, width: 3840, height: 2160, bitrate: 40_000_000, framerate: 24, colorGamut: "rec2020"}
  const [pq, hlg] = await Promise.all([
    ask(type, {...base, transferFunction: "pq", hdrMetadataType: "smpteSt2086"}),
    ask(type, {...base, transferFunction: "hlg"}),
  ])
  return {hdr10: !!pq?.supported, hlg: !!hlg?.supported}
}

/** Whether the screen shows HDR now: checked every playback, as the window can move screens. */
const hdrScreen = () => matchMedia("(dynamic-range: high)").matches

// ---------------------------------------------------------------- probing

async function runProbes() {
  const p = paths()
  const stream = p.hlsJs ? p.segments : p.file
  const streamType = p.hlsJs ? "media-source" : "file"

  const pathVideo = async (variant, type, codec) => {
    if (!variant) return undefined
    const contentType = `${variant.container}; codecs="${variant.codecs}"`
    const tenBit = (variant.limits.maxBitDepth ?? 8) >= 10 && codec !== "h264"
    const [size, hdr] = await Promise.all([sizeLimits(type, contentType), tenBit ? hdrDecoding(type, contentType) : undefined])
    return {variant, size, hdr}
  }

  const video = Object.fromEntries(
    await Promise.all(
      Object.keys(VIDEO).map(async (codec) => {
        const [file, streamed] = await Promise.all([
          pathVideo(firstVariant(p.file, codec), "file", codec),
          p.hlsJs || p.nativeHls ? pathVideo(firstVariant(stream, codec), streamType, codec) : undefined,
        ])
        return [codec, {file, stream: streamed}]
      }),
    ),
  )

  const audio = {}
  for (const [name, mime] of Object.entries(AUDIO)) {
    audio[name] = {
      mp4File: !!mime.mp4 && p.file(`audio/mp4; codecs="${mime.mp4}"`),
      webmFile: !!mime.webm && p.file(`audio/webm; codecs="${mime.webm}"`),
      stream: !!mime.mp4 && stream(`audio/mp4; codecs="${mime.mp4}"`),
    }
  }

  const av1 = VIDEO.av1.at(-1)
  return {
    version: PROBE_VERSION,
    at: Date.now(),
    userAgent: navigator.userAgent,
    hlsJs: p.hlsJs,
    nativeHls: p.nativeHls,
    video,
    av1InWebm: p.file(`video/webm; codecs="${av1.codecs}"`),
    mov: p.file("video/quicktime"),
    audio,
    dolbyVision: {
      profile5: p.file(DOLBY_VISION.profile5) || stream(DOLBY_VISION.profile5),
      profile8: p.file(DOLBY_VISION.profile8) || stream(DOLBY_VISION.profile8),
    },
    subtitles: canRenderSubtitles(),
  }
}

// ---------------------------------------------------------------- cache

/** What localStorage holds: {results, learned, learnedOn}. Unreadable storage is a fresh start. */
function read() {
  const raw = localStorage.getItem(KEY)
  if (!raw) return {}
  try {
    return JSON.parse(raw)
  } catch (err) {
    console.warn(`[player] discarding the unreadable ${KEY} in localStorage:`, err)
    return {}
  }
}

const write = (stored) => localStorage.setItem(KEY, JSON.stringify(stored))

async function probeResults() {
  const {results} = read()
  const fresh =
    results?.version === PROBE_VERSION && results.userAgent === navigator.userAgent && Date.now() - results.at < MAX_AGE_MS
  if (fresh) return results
  const probed = await runProbes()
  write({...read(), results: probed})
  return probed
}

function learnedLimits() {
  const stored = read()
  return stored.learnedOn === navigator.userAgent ? (stored.learned ?? {}) : {}
}

/** Remembers a limit playback ran into. False if it was already known. */
function learn(codec, limits) {
  const stored = read()
  const learned = learnedLimits()
  const before = JSON.stringify(learned[codec] ?? {})
  learned[codec] = stricter(learned[codec], limits)
  if (JSON.stringify(learned[codec]) === before) return false
  write({...stored, learned, learnedOn: navigator.userAgent})
  return true
}

// ---------------------------------------------------------------- the Device

/** The stricter of two sets of limits: lower maxima, shared profiles. */
function stricter(a, b) {
  if (!a) return {...b}
  if (!b) return {...a}
  const out = {...a, ...b}
  for (const key of ["maxLevel", "maxBitDepth", "maxWidth", "maxHeight", "maxFrameRate", "maxChannels", "maxSampleRate", "maxBitrate"]) {
    const values = [a[key], b[key]].filter((v) => v !== undefined)
    if (values.length) out[key] = Math.min(...values)
  }
  if (a.profiles && b.profiles) out.profiles = a.profiles.filter((p) => b.profiles.includes(p))
  if (a.dynamicRange && b.dynamicRange) out.dynamicRange = a.dynamicRange.filter((r) => b.dynamicRange.includes(r))
  if (a.interlaced === false || b.interlaced === false) out.interlaced = false
  return out
}

function buildDevice(r, {noDirectPlay, hdr, learned}) {
  const codecs = {}
  const fileVideo = []
  const streamVideo = []

  for (const [codec, {file, stream}] of Object.entries(r.video)) {
    const usable = [file, stream].filter((p) => p && p.size?.maxWidth !== 0)
    if (!usable.length) continue

    let limits
    for (const p of usable) limits = stricter(limits, {...p.variant.limits, ...p.size})
    // Browsers don't deinterlace: interlaced video has to be transcoded.
    limits.interlaced = false

    const ranges = ["SDR"]
    const all = (pick) => usable.every((p) => p.hdr && pick(p.hdr))
    // HDR10 and HLG play wherever the browser decodes them, SDR screen or not: the browser maps
    // them to the screen, and a copied stream costs the server nothing, where tone mapping does.
    if (all((h) => h.hdr10)) ranges.push("HDR10")
    if (all((h) => h.hlg)) ranges.push("HLG")
    if (codec === "hevc") {
      if (r.dolbyVision.profile8) {
        ranges.push("DOLBY_VISION_SDR")
        if (ranges.includes("HDR10")) ranges.push("DOLBY_VISION_HDR10")
        if (ranges.includes("HLG")) ranges.push("DOLBY_VISION_HLG")
      }
      if (r.dolbyVision.profile5 && hdr) ranges.push("DOLBY_VISION")
    }
    limits.dynamicRange = ranges

    codecs[codec] = limits
    if (file && file.size?.maxWidth !== 0) fileVideo.push(codec)
    if (stream && stream.size?.maxWidth !== 0) streamVideo.push(codec)
  }

  const mp4Audio = []
  const webmAudio = []
  const streamAudio = []
  for (const [codec, a] of Object.entries(r.audio)) {
    if (!a.mp4File && !a.webmFile && !a.stream) continue
    codecs[codec] = {}
    if (a.mp4File) mp4Audio.push(codec)
    if (a.webmFile) webmAudio.push(codec)
    if (a.stream) streamAudio.push(codec)
  }

  if (r.subtitles) for (const codec of ["ass", "ssa", "subrip", "webvtt"]) codecs[codec] = {}

  for (const [codec, limits] of Object.entries(learned)) {
    if (codecs[codec]) codecs[codec] = stricter(codecs[codec], limits)
  }

  const directPlay = []
  if (!noDirectPlay) {
    const mp4Video = fileVideo.filter((c) => VIDEO[c][0].container === "video/mp4")
    const webmVideo = [
      ...fileVideo.filter((c) => VIDEO[c][0].container === "video/webm"),
      ...(r.av1InWebm && fileVideo.includes("av1") ? ["av1"] : []),
    ]
    if (mp4Video.length) directPlay.push({container: "mp4", codecs: [...mp4Video, ...mp4Audio]})
    if (webmVideo.length) directPlay.push({container: "webm", codecs: [...webmVideo, ...webmAudio]})
    if (r.mov && mp4Video.length) directPlay.push({container: "mov", codecs: [...mp4Video, ...mp4Audio]})
  }

  // A transcode encodes to the first codec the server can: h264 is the cheapest for it and
  // the safest for the browser.
  const order = ["h264", "hevc", "av1", "vp9", "aac", "opus", "eac3", "ac3", "flac", "mp3"]
  const streaming =
    (r.hlsJs || r.nativeHls) && streamVideo.length
      ? {protocol: "hls", segments: ["fmp4", "ts"], codecs: order.filter((c) => streamVideo.includes(c) || streamAudio.includes(c))}
      : null

  return {name: deviceName(r.userAgent), codecs, directPlay, streaming, subtitles: {convert: r.subtitles, burn: true}}
}

function deviceName(ua) {
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "Browser"
  const os = /Windows/.test(ua) ? "Windows" : /Mac OS X/.test(ua) ? "macOS" : /Android/.test(ua) ? "Android" : /iPhone|iPad/.test(ua) ? "iOS" : /Linux/.test(ua) ? "Linux" : ""
  return os ? `${browser} / ${os}` : browser
}

/**
 * This browser as a Device. `noDirectPlay` leaves direct play out so the server remuxes:
 * needed for an audio track other than the file's default, which <video> can't pick.
 */
export async function detectDevice(noDirectPlay) {
  return buildDevice(await probeResults(), {noDirectPlay, hdr: hdrScreen(), learned: learnedLimits()})
}

/** AAC channel configurations (ISO 14496-3 table 1.19 and later) to channel counts. */
const AAC_CONFIG_CHANNELS = {1: 1, 2: 2, 3: 3, 4: 4, 5: 5, 6: 6, 7: 8, 11: 7, 12: 8, 13: 24, 14: 8}

/**
 * Turns a decoder error the probes didn't predict into a limit for next time. A sentence for
 * the viewer when something was learned (and playback should be asked for again), else undefined.
 */
export function learnFromFailure(message) {
  const aac = /Channel Configuration\((\d+)\)/i.exec(message)
  if (!aac) return undefined
  const channels = AAC_CONFIG_CHANNELS[Number(aac[1])] ?? 8
  const maxChannels = channels > 6 ? 6 : 2
  if (!learn("aac", {maxChannels})) return undefined
  return `This browser can't decode ${channels}-channel AAC, so the server will send ${maxChannels === 6 ? "5.1" : "stereo"} instead.`
}
