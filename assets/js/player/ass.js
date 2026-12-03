// Turns any text subtitle the server delivers into ASS, the one format libass (JASSUB) renders:
// ASS/SSA pass through untouched; SRT and WebVTT are converted with <i>/<b>/<u>/<font color>
// kept as ASS overrides and one readable default style.

const detectFormat = (text) => {
  const head = text.trimStart().slice(0, 64)
  if (/^\[Script Info\]/i.test(head)) return "ass"
  if (/^WEBVTT/.test(head)) return "vtt"
  return "srt"
}

export function toAss(text) {
  const clean = text.replace(/^﻿/, "").replace(/\r\n?/g, "\n")
  const format = detectFormat(clean)
  if (format === "ass") return clean
  return buildAss(parseBlocks(clean, format === "vtt"))
}

const TIME = /(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})/

function seconds(stamp) {
  const m = TIME.exec(stamp)
  if (!m) return undefined
  const [, h = "0", min, s, frac] = m
  return Number(h) * 3600 + Number(min) * 60 + Number(s) + Number(frac.padEnd(3, "0")) / 1000
}

/** Cues as {start, end, text}: seconds, and ASS-formatted text. */
function parseBlocks(text, isVtt) {
  const cues = []
  for (const block of text.split(/\n{2,}/)) {
    const lines = block.split("\n")
    const timing = lines.findIndex((l) => l.includes("-->"))
    if (timing < 0) continue // a header, NOTE, STYLE or REGION block
    const [from, rest] = lines[timing].split("-->")
    const start = seconds(from)
    const end = seconds(rest ?? "")
    if (start === undefined || end === undefined || end <= start) continue
    const body = lines.slice(timing + 1).join("\n").trim()
    if (body) cues.push({start, end, text: markup(body, isVtt)})
  }
  return cues
}

const NAMED_COLORS = {
  white: "ffffff", black: "000000", red: "ff0000", green: "00ff00", blue: "0000ff",
  yellow: "ffff00", cyan: "00ffff", magenta: "ff00ff", lime: "00ff00",
}

/** "#rrggbb" / "red" -> ASS "&HBBGGRR&". */
function assColor(color) {
  const hex = color.startsWith("#") ? color.slice(1) : NAMED_COLORS[color.toLowerCase()]
  if (!hex || !/^[0-9a-f]{6}$/i.test(hex)) return undefined
  return `&H${hex.slice(4, 6)}${hex.slice(2, 4)}${hex.slice(0, 2)}&`.toUpperCase()
}

function markup(body, isVtt) {
  // Braces would open ASS override blocks.
  let out = body.replace(/\{/g, "(").replace(/\}/g, ")")
  if (isVtt) {
    out = out
      .replace(/<\d{2}:[\d:.]+>/g, "") // karaoke timestamps
      .replace(/<v(?:\.[^ >]*)?\s+([^>]*)>/g, "") // voice spans: drop the tag, keep the words
      .replace(/<\/?(?:c|v|lang|ruby|rt)(?:[.\s][^>]*)?>/g, "")
  }
  return out
    .replace(/<(\/?)([ibu])>/gi, (_, close, tag) => `{\\${tag.toLowerCase()}${close ? 0 : 1}}`)
    .replace(/<font[^>]*color\s*=\s*["']?([^"' >]+)["']?[^>]*>/gi, (_, c) => {
      const ass = assColor(c)
      return ass ? `{\\c${ass}}` : ""
    })
    .replace(/<\/font>/gi, "{\\c}")
    .replace(/<[^>]+>/g, "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&nbsp;/g, " ")
    .replace(/\n/g, "\\N")
}

function assTime(t) {
  const cs = Math.round(t * 100)
  const h = Math.floor(cs / 360000)
  const m = Math.floor((cs % 360000) / 6000)
  const s = Math.floor((cs % 6000) / 100)
  return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${String(cs % 100).padStart(2, "0")}`
}

// "Liberation Sans" is JASSUB's bundled default font.
const HEADER = `[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
ScaledBorderAndShadow: yes
WrapStyle: 0

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Liberation Sans,66,&H00FFFFFF,&H000000FF,&H00101010,&H96000000,0,0,0,0,100,100,0,0,1,3.2,1.2,2,140,140,64,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
`

const buildAss = (cues) =>
  HEADER + cues.map((c) => `Dialogue: 0,${assTime(c.start)},${assTime(c.end)},Default,,0,0,0,,${c.text}`).join("\n") + "\n"
