// Building the player's DOM without a framework.

/**
 * An element: `on*` props are listeners, `style` is a map of CSS properties (kebab-case,
 * custom properties too), `html` is trusted markup (the icons below, never data), anything
 * else is an attribute (`true` for a bare one; null, undefined and false leave it out).
 */
export function h(tag, props = {}, ...children) {
  const el = document.createElement(tag)
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue
    if (key.startsWith("on")) el.addEventListener(key.slice(2).toLowerCase(), value)
    else if (key === "class") el.className = value
    else if (key === "style") setStyle(el, value)
    else if (key === "html") el.innerHTML = value
    else el.setAttribute(key, value === true ? "" : value)
  }
  el.append(...children.flat().filter((c) => c != null && c !== false))
  return el
}

export function setStyle(el, style) {
  for (const [property, value] of Object.entries(style)) el.style.setProperty(property, value)
}

const svg = (body, attrs = 'fill="currentColor"') =>
  `<svg viewBox="0 0 24 24" width="24" height="24" ${attrs} aria-hidden="true">${body}</svg>`

const stroke = 'stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"'

const skip = (forward) =>
  svg(
    `<path d="${forward ? "M19 12a7 7 0 1 1-2.05-4.95M19 4v4h-4" : "M5 12a7 7 0 1 0 2.05-4.95M5 4v4h4"}" stroke-linecap="round" stroke-linejoin="round"/>` +
      `<text x="12" y="15.5" font-size="7.5" font-weight="700" text-anchor="middle" fill="currentColor" stroke="none">10</text>`,
    'fill="none" stroke="currentColor" stroke-width="2"',
  )

export const ICONS = {
  play: svg('<path d="M8 5.14v13.72a1 1 0 0 0 1.52.85l11-6.86a1 1 0 0 0 0-1.7l-11-6.86A1 1 0 0 0 8 5.14z"/>'),
  pause: svg('<rect x="6" y="4.5" width="4" height="15" rx="1"/><rect x="14" y="4.5" width="4" height="15" rx="1"/>'),
  back: svg('<path d="M15.4 4.6a1 1 0 0 1 0 1.4L9.4 12l6 6a1 1 0 1 1-1.4 1.4l-6.7-6.7a1 1 0 0 1 0-1.4l6.7-6.7a1 1 0 0 1 1.4 0z"/>'),
  rewind: skip(false),
  forward: skip(true),
  volume(level, muted) {
    const speaker = '<path d="M11 5.5 6.5 9H4a1 1 0 0 0-1 1v4a1 1 0 0 0 1 1h2.5l4.5 3.5a.6.6 0 0 0 1-.47V5.97a.6.6 0 0 0-1-.47z"/>'
    if (muted || level === 0) return svg(`${speaker}<path d="m15.5 9.5 5 5m0-5-5 5" ${stroke}/>`)
    const loud = level > 0.5 ? `<path d="M17.6 6.6a7.6 7.6 0 0 1 0 10.8" ${stroke}/>` : ""
    return svg(`${speaker}<path d="M15 9.2a4 4 0 0 1 0 5.6" ${stroke}/>${loud}`)
  },
  subtitles: (on) =>
    svg(
      `<rect x="2.5" y="5" width="19" height="14" rx="2.5" fill="${on ? "currentColor" : "none"}" stroke="currentColor" stroke-width="2"/>` +
        `<path d="M10.5 10.2a2.3 2.3 0 1 0 0 3.6M17.5 10.2a2.3 2.3 0 1 0 0 3.6" stroke="${on ? "#000" : "currentColor"}" stroke-width="1.8" fill="none" stroke-linecap="round"/>`,
    ),
  audio: svg(
    '<path d="M12 3a1 1 0 0 1 1 1v16a1 1 0 1 1-2 0V4a1 1 0 0 1 1-1zM7 7a1 1 0 0 1 1 1v8a1 1 0 1 1-2 0V8a1 1 0 0 1 1-1zm10 0a1 1 0 0 1 1 1v8a1 1 0 1 1-2 0V8a1 1 0 0 1 1-1zM2 10a1 1 0 0 1 1 1v2a1 1 0 1 1-2 0v-2a1 1 0 0 1 1-1zm20 0a1 1 0 0 1 1 1v2a1 1 0 1 1-2 0v-2a1 1 0 0 1 1-1z"/>',
  ),
  textSize: svg(
    '<path d="M9.5 5h-2L2 19h2.3l1.2-3.2h6L12.7 19H15zM6.3 14l2.2-6 2.2 6zM17.5 9h-1.8L12 19h1.8l.8-2.2h4.1l.8 2.2h1.8zm-2.4 6.2 1.5-4.1 1.5 4.1z"/>',
  ),
  speed: svg(
    '<path d="M12 4a9 9 0 0 0-7.8 13.5 1 1 0 0 0 .87.5h13.86a1 1 0 0 0 .87-.5A9 9 0 0 0 12 4zm4.2 4.4-3.1 4.6a1.6 1.6 0 1 1-1.7-1.3l4.3-3.8a.3.3 0 0 1 .5.5z"/>',
  ),
  stats: svg(
    '<path d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm0 4.5a1.3 1.3 0 1 1 0 2.6 1.3 1.3 0 0 1 0-2.6zM13.3 17h-2.6v-6.5h2.6z"/>',
  ),
  pip: svg(
    '<path d="M3 5.5A1.5 1.5 0 0 1 4.5 4h15A1.5 1.5 0 0 1 21 5.5V11h-2V6H5v12h6v2H4.5A1.5 1.5 0 0 1 3 18.5z"/><rect x="13" y="13" width="9" height="7" rx="1"/>',
  ),
  fullscreen: (active) =>
    svg(
      active
        ? `<path d="M8 3v3a2 2 0 0 1-2 2H3m18 0h-3a2 2 0 0 1-2-2V3m0 18v-3a2 2 0 0 1 2-2h3M3 16h3a2 2 0 0 1 2 2v3" ${stroke}/>`
        : `<path d="M3 8V5a2 2 0 0 1 2-2h3m8 0h3a2 2 0 0 1 2 2v3m0 8v3a2 2 0 0 1-2 2h-3m-8 0H5a2 2 0 0 1-2-2v-3" ${stroke}/>`,
    ),
  check: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2.5" aria-hidden="true"><path d="m5 12.5 4.5 4.5L19 7.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
}
