// The popovers above the control bar: a list of choices, and the stats panel.
import {h, ICONS} from "./dom"
import {channelsLabel, codecName, describeLimits, formatBitrate, formatBytes, formatTime, videoLabel} from "./format"

/**
 * A list of choices, `options` being [{value, label, detail}]. Arrow keys move, Escape closes;
 * the selected choice takes focus when it's put on the page (`focus()`).
 */
export function menu({id, title, options, selected, onSelect, onClose, note, footer}) {
  const items = options.map((option) => {
    const checked = option.value === selected
    return h(
      "li",
      {role: "none"},
      h(
        "button",
        {
          type: "button",
          role: "menuitemradio",
          class: "player-menu__item",
          "aria-checked": String(checked),
          onClick: () => onSelect(option.value),
        },
        h("span", {class: "player-menu__check", html: checked ? ICONS.check : ""}),
        h(
          "span",
          {class: "player-menu__text"},
          h("span", {class: "player-menu__label"}, option.label),
          option.detail && h("span", {class: "player-menu__detail"}, option.detail),
        ),
      ),
    )
  })
  const list = h("ul", {class: "player-menu__list", role: "menu"}, items)
  const buttons = () => [...list.querySelectorAll("button")]

  const onKeydown = (e) => {
    const all = buttons()
    const i = all.indexOf(document.activeElement)
    if (e.key === "ArrowDown") all[(i + 1) % all.length].focus()
    else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length].focus()
    else if (e.key === "Escape") onClose()
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  const el = h(
    "div",
    {id, class: "player-menu", role: "dialog", "aria-label": title, onKeydown},
    h("p", {class: "player-menu__title"}, title),
    list,
    footer,
    note && h("p", {class: "player-menu__note"}, note),
  )
  const focus = () => (list.querySelector('[aria-checked="true"]') ?? buttons()[0])?.focus({preventScroll: true})
  return {el, focus}
}

/** "+0.5 s", "−1.0 s", "0.0 s". */
export const formatDelay = (seconds) => `${seconds > 0 ? "+" : seconds < 0 ? "−" : ""}${Math.abs(seconds).toFixed(1)} s`

/** The subtitle delay: {el, show(seconds)}. `onStep` is given ±0.1; `onReset` puts it back to 0. */
export function delayStepper({value, onStep, onReset}) {
  const button = (id, label, text, onClick) =>
    h("button", {type: "button", id, class: "player-menu__step", "aria-label": label, title: label, onClick}, text)
  const current = button("player-subtitle-delay-value", "Reset subtitle delay", formatDelay(value), onReset)
  const el = h(
    "div",
    {class: "player-menu__delay"},
    h("span", {class: "player-menu__label"}, "Delay"),
    button("player-subtitle-earlier", "Subtitles earlier (z)", "−", () => onStep(-0.1)),
    current,
    button("player-subtitle-later", "Subtitles later (x)", "+", () => onStep(0.1)),
  )
  return {el, show: (seconds) => (current.textContent = formatDelay(seconds))}
}

const SUBTITLE_CODECS = new Set(["ass", "ssa", "subrip", "webvtt"])

const METHOD = {DIRECT: "Direct play", REMUX: "Remux (HLS)", TRANSCODE: "Transcode (HLS)", UNPLAYABLE: "Unplayable"}

/**
 * The stats panel's sections, [{title, rows: [[label, value]]}], from `p`: {video, playback,
 * engine, file, videoStream, audioStream, subtitleStream, subtitleDelivery, device}.
 */
function statsSections(p) {
  const v = p.video
  const playback = p.playback
  const f = p.file
  const hls = p.engine?.hls
  const quality = v.getVideoPlaybackQuality?.()
  let bufferAhead = 0
  for (let i = 0; i < v.buffered.length; i++) {
    if (v.buffered.start(i) <= v.currentTime + 0.25 && v.buffered.end(i) >= v.currentTime) {
      bufferAhead = v.buffered.end(i) - v.currentTime
    }
  }
  const level = hls && hls.currentLevel >= 0 ? hls.levels[hls.currentLevel] : undefined
  const {videoStream: vs, audioStream: as, subtitleStream: ss, device} = p

  return [
    {
      title: "Playback",
      rows: [
        ["Method", playback ? (METHOD[playback.method] ?? playback.method) : "—"],
        ["Player", p.engine?.kind ?? "—"],
        ...(playback?.reasons ?? []).map((r, i) => [i === 0 ? "Why" : "", r]),
        ...(playback?.session ? [["Session", playback.session.slice(0, 8)]] : []),
      ],
    },
    {
      title: "Source",
      rows: [
        ["File", f ? f.path.split(/[\\/]/).pop() : "—"],
        ["Container", f?.container ?? "—"],
        ["Size", formatBytes(f?.sizeBytes)],
        ["Bitrate", formatBitrate(f?.bitRate)],
      ],
    },
    {
      title: "Tracks",
      rows: [
        ["Video", vs ? [codecName(vs.codec), vs.profile, videoLabel(vs)].filter(Boolean).join(" · ") : "—"],
        [
          "Audio",
          as
            ? [codecName(as.codec), channelsLabel(as), as.sampleRate && `${as.sampleRate / 1000} kHz`, as.language]
                .filter(Boolean)
                .join(" · ")
            : "—",
        ],
        ["Subtitles", ss ? `${codecName(ss.codec)} · ${p.subtitleDelivery}` : "Off"],
      ],
    },
    {
      title: "Live",
      rows: [
        ["Decoded", v.videoWidth ? `${v.videoWidth}×${v.videoHeight}` : "—"],
        [
          "Viewport",
          `${Math.round(v.clientWidth * devicePixelRatio)}×${Math.round(v.clientHeight * devicePixelRatio)} (×${devicePixelRatio})`,
        ],
        ["Frames", quality ? `${quality.droppedVideoFrames} dropped of ${quality.totalVideoFrames}` : "—"],
        ["Buffer", `${bufferAhead.toFixed(1)} s ahead`],
        ...(level
          ? [
              [
                "Stream",
                [level.width && `${level.width}×${level.height}`, level.videoCodec, level.audioCodec, formatBitrate(level.bitrate)]
                  .filter(Boolean)
                  .join(" · "),
              ],
              ["Bandwidth", formatBitrate(hls.bandwidthEstimate)],
            ]
          : []),
        ["Position", `${formatTime(v.currentTime)} / ${formatTime(v.duration)}`],
        ["Speed", `${v.playbackRate}×`],
      ],
    },
    {
      title: "Device (sent to the server)",
      rows: device
        ? [
            ...Object.entries(device.codecs)
              .filter(([codec]) => !SUBTITLE_CODECS.has(codec))
              .map(([codec, limits]) => [codecName(codec), describeLimits(limits)]),
            ["Direct play", device.directPlay.map((d) => d.container).join(", ") || "none"],
            ["Streaming", device.streaming ? `HLS · ${device.streaming.codecs.map(codecName).join(", ")}` : "none"],
            [
              "Subtitles",
              Object.keys(device.codecs).some((c) => SUBTITLE_CODECS.has(c)) ? "rendered here (libass)" : "burned in only",
            ],
          ]
        : [["", "not sent yet"]],
    },
  ]
}

/**
 * The stats panel: {el, refresh(props)}. `refresh` rewrites the values in place while the
 * rows stay the same, so text selected in the panel survives the once-a-second update.
 */
export function statsPanel(props, onClose) {
  const body = h("div")
  const el = h(
    "div",
    {id: "player-stats", class: "player-stats", role: "dialog", "aria-label": "Playback stats"},
    h(
      "header",
      {class: "player-stats__header"},
      h("p", {class: "player-menu__title"}, "Stats for nerds"),
      h("button", {type: "button", class: "player-stats__close", "aria-label": "Close stats", onClick: onClose}, "×"),
    ),
    body,
  )
  let shape = ""

  function refresh(next) {
    const sections = statsSections(next)
    const nextShape = JSON.stringify(sections.map((s) => [s.title, s.rows.map(([label]) => label)]))
    if (nextShape === shape) {
      const values = body.querySelectorAll("dd")
      sections.flatMap((s) => s.rows).forEach(([, value], i) => (values[i].textContent = value || "—"))
      return
    }
    shape = nextShape
    body.replaceChildren(
      ...sections.map((section) =>
        h(
          "section",
          {class: "player-stats__section"},
          h("h3", {class: "player-stats__heading"}, section.title),
          h("dl", {class: "player-stats__rows"}, section.rows.flatMap(([label, value]) => [h("dt", {}, label), h("dd", {}, value || "—")])),
        ),
      ),
    )
  }

  refresh(props)
  return {el, refresh}
}
