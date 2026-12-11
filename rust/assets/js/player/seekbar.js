// The seek bar: played, buffered, intro/credits segments, and a hover tooltip with the trickplay
// thumbnail. It seeks once, on release: every seek past the buffer restarts a transcode.
import {formatTime} from "./format"
import {h, setStyle} from "./dom"

/**
 * {el, update(view)}: `view` is {current, duration, buffered: [[start, end]], segments,
 * trickplay}. `onScrub` gets the time while dragging, and undefined when it ends.
 */
export function createSeekBar({onSeek, onScrub}) {
  let view = {current: 0, duration: 0, buffered: [], segments: [], trickplay: null}
  let hover
  let dragging

  const buffered = h("div")
  const segments = h("div")
  const played = h("div", {class: "seekbar__played"})
  const hoverFill = h("div", {class: "seekbar__hover", hidden: true})
  const thumb = h("div", {class: "seekbar__thumb"})
  const preview = h("div", {class: "seekbar__preview", hidden: true})
  const tooltipTime = h("span")
  const tooltip = h("div", {class: "seekbar__tooltip", hidden: true}, preview, tooltipTime)
  const rail = h("div", {class: "seekbar__rail"}, buffered, segments, played, hoverFill)

  const el = h(
    "div",
    {
      id: "player-seek",
      class: "seekbar",
      role: "slider",
      tabindex: "0",
      "aria-label": "Seek",
      "aria-valuemin": "0",
      onPointerdown,
      onPointermove,
      onPointerup,
      onPointercancel: onPointerup,
      onPointerleave: () => {
        hover = undefined
        draw()
      },
      onKeydown,
    },
    rail,
    thumb,
    tooltip,
  )

  const fraction = (seconds) => (view.duration > 0 ? Math.min(1, Math.max(0, seconds / view.duration)) : 0)
  const percent = (seconds) => `${fraction(seconds) * 100}%`

  function at(clientX) {
    const rect = el.getBoundingClientRect()
    return Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)) * view.duration
  }

  function onPointerdown(e) {
    if (e.button !== 0 || !view.duration) return
    el.setPointerCapture(e.pointerId)
    dragging = at(e.clientX)
    onScrub(dragging)
    draw()
  }

  function onPointermove(e) {
    hover = at(e.clientX)
    if (dragging !== undefined) {
      dragging = hover
      onScrub(dragging)
    }
    draw()
  }

  function onPointerup(e) {
    if (dragging === undefined) return
    el.releasePointerCapture(e.pointerId)
    dragging = undefined
    onScrub(undefined)
    onSeek(at(e.clientX))
    draw()
  }

  function onKeydown(e) {
    const step = {ArrowLeft: -5, ArrowRight: 5, PageDown: -60, PageUp: 60}[e.key]
    if (step !== undefined) onSeek(Math.min(view.duration, Math.max(0, view.current + step)))
    else if (e.key === "Home") onSeek(0)
    else if (e.key === "End") onSeek(Math.max(0, view.duration - 1))
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  /** The trickplay tile for `t` seconds, as background styles; null without trickplay. */
  function tile(t) {
    const tp = view.trickplay
    if (!tp || tp.thumbnailCount === 0) return null
    const index = Math.min(tp.thumbnailCount - 1, Math.max(0, Math.floor((t * 1000) / tp.intervalMs)))
    const perSheet = tp.tileColumns * tp.tileRows
    const inSheet = index % perSheet
    return {
      width: `${tp.width}px`,
      height: `${tp.height}px`,
      "background-image": `url("${tp.sheets[Math.floor(index / perSheet)]}")`,
      "background-position": `-${(inSheet % tp.tileColumns) * tp.width}px -${Math.floor(inSheet / tp.tileColumns) * tp.height}px`,
    }
  }

  function draw() {
    const shown = dragging ?? view.current
    const pointed = dragging ?? hover
    el.classList.toggle("seekbar--active", dragging !== undefined)
    el.setAttribute("aria-valuemax", String(Math.round(view.duration)))
    el.setAttribute("aria-valuenow", String(Math.round(shown)))
    el.setAttribute("aria-valuetext", `${formatTime(shown)} of ${formatTime(view.duration)}`)
    played.style.width = percent(shown)
    thumb.style.left = percent(shown)

    hoverFill.hidden = hover === undefined
    if (hover !== undefined) hoverFill.style.width = percent(hover)

    tooltip.hidden = pointed === undefined
    if (pointed !== undefined) {
      tooltip.style.left = percent(pointed)
      tooltipTime.textContent = formatTime(pointed)
      const style = tile(pointed)
      preview.hidden = !style
      if (style) setStyle(preview, style)
    }
  }

  /** A bar from `start` to `end` seconds. */
  const span = (cls, start, end) =>
    h("div", {class: cls, style: {left: percent(start), width: `${(fraction(end) - fraction(start)) * 100}%`}})

  function update(next) {
    const previous = view
    view = next
    const resized = next.duration !== previous.duration
    if (resized || next.buffered !== previous.buffered) {
      buffered.replaceChildren(...next.buffered.map(([start, end]) => span("seekbar__buffered", start, end)))
    }
    if (resized || next.segments !== previous.segments) {
      segments.replaceChildren(
        ...next.segments.map((s) => span(`seekbar__segment seekbar__segment--${s.type}`, s.startMs / 1000, s.endMs / 1000)),
      )
    }
    draw()
  }

  return {el, update}
}
