// Renders text subtitles over the video with libass: JASSUB, WebAssembly in a worker, drawing
// to a canvas it puts right after the <video>. One renderer per player; tracks are swapped in
// place. JASSUB and its dependencies are vendored in assets/vendor/packages; its worker is
// built on its own (the `jassub_worker` esbuild profile) as /assets/js/jassub-worker.js.
import JASSUB from "jassub"
import wasmUrl from "jassub/dist/wasm/jassub-worker.wasm"
import modernWasmUrl from "jassub/dist/wasm/jassub-worker-modern.wasm"
import defaultFontUrl from "jassub/dist/default.woff2"
import {toAss} from "./ass"

const WORKER_URL = "/assets/js/jassub-worker.js"
/** libass's thread scripts, copied beside it by build.rs: the bundle has no import.meta.url to find them by. */
const WASM_WORKER_URL = "/assets/js/wasm/jassub-worker.js"
const MODERN_WASM_WORKER_URL = "/assets/js/wasm/jassub-worker-modern.js"

/** JASSUB needs WebAssembly, a worker and an OffscreenCanvas to draw into. */
export const canRenderSubtitles = () =>
  typeof WebAssembly === "object" &&
  typeof Worker === "function" &&
  typeof OffscreenCanvas === "function" &&
  "transferControlToOffscreen" in HTMLCanvasElement.prototype

/** The worker fetches from its own base URL: hand it absolute ones. */
const absolute = (url) => new URL(url, location.href).href

export class SubtitleRenderer {
  #video
  #instance
  #loading
  /** Font paths already handed to libass. */
  #fonts = new Set()
  #scale = 1
  #delay = 0
  /** The loaded track's styles as the file wrote them: the sizes #scale applies to. */
  #styles

  constructor(video) {
    this.#video = video
  }

  /**
   * Fetches the subtitle file (ASS, SSA, SRT or WebVTT) and shows it, with `fonts`: the
   * file's attached fonts, which its ASS styles name.
   */
  async show(url, fonts) {
    this.#loading?.abort()
    const loading = (this.#loading = new AbortController())
    const res = await fetch(url, {signal: loading.signal, credentials: "same-origin"})
    if (!res.ok) throw new Error(`GET ${url} failed (${res.status})`)
    const ass = toAss(await res.text())
    if (loading.signal.aborted) return

    const newFonts = fonts.map(absolute).filter((f) => !this.#fonts.has(f))
    newFonts.forEach((f) => this.#fonts.add(f))

    if (!this.#instance) {
      this.#instance = new JASSUB({
        video: this.#video,
        subContent: ass,
        timeOffset: -this.#delay,
        workerUrl: WORKER_URL,
        wasmUrl: absolute(wasmUrl),
        modernWasmUrl: absolute(modernWasmUrl),
        wasmWorkerUrl: absolute(WASM_WORKER_URL),
        modernWasmWorkerUrl: absolute(MODERN_WASM_WORKER_URL),
        // Loaded before the first frame, so styled lines don't flash in the fallback font.
        fonts: newFonts,
        availableFonts: {"liberation sans": absolute(defaultFontUrl)},
        defaultFont: "liberation sans",
        // Fonts a script names that neither the file nor JASSUB has: try the viewer's own.
        queryFonts: "local",
      })
      await this.#instance.ready
    } else {
      if (newFonts.length) await this.#instance.renderer.addFonts(newFonts)
      await this.#instance.renderer.setTrack(ass)
    }
    this.#styles = undefined
    await this.#applyScale()
  }

  /** Makes text bigger or smaller than the file asks for (1 is as written); kept for later tracks. */
  async setScale(scale) {
    this.#scale = scale
    await this.#applyScale()
  }

  /** Shows lines `seconds` later than the file says (negative: earlier); kept for later tracks. */
  async setDelay(seconds) {
    this.#delay = seconds
    if (this.#instance) this.#instance.timeOffset = -seconds
    // Still starting: its first frame will use it.
    if (!this.#instance?.renderer) return
    // A paused video sends no frames: draw this one again.
    await this.#instance.resize(true)
  }

  /** Every style's text, outline and shadow scale together, so the file's relative sizes hold. */
  async #applyScale() {
    const renderer = this.#instance?.renderer
    if (!renderer) return
    this.#styles ??= await renderer.getStyles()
    const scale = this.#scale
    await Promise.all(
      this.#styles.map((s, i) =>
        renderer.setStyle({...s, FontSize: s.FontSize * scale, Outline: s.Outline * scale, Shadow: s.Shadow * scale}, i),
      ),
    )
  }

  async hide() {
    this.#loading?.abort()
    this.#styles = undefined
    await this.#instance?.renderer.freeTrack()
  }

  async destroy() {
    this.#loading?.abort()
    const instance = this.#instance
    this.#instance = undefined
    await instance?.destroy()
  }
}
