// The audiobook player for ThaliaWeb.ListenLive. The page's markup is rendered by the LiveView
// (in a phx-update="ignore" container); this plays the book in its data-book and keeps that
// markup up to date.
//
// A book is parts (files) played one after another; positions here are in ms on the book's
// timeline, which runs through the parts in order. Each part plays as a plain file when the
// browser says it can (canPlayType on the part's MIME type), else, or when that fails, it's
// streamed through POST /api/v1/items/{id}/playback with the part's fileId (remuxed or
// transcoded to HLS by the server, played by ../player/engine).
import {endSession, reportProgress, startPlayback} from "../player/api"
import {detectDevice} from "../player/device"
import {attach} from "../player/engine"

const REPORT_EVERY_MS = 15_000
const BACK_MS = 15_000
const FORWARD_MS = 30_000
// "Previous chapter" past this far into one goes back to its start instead.
const RESTART_CHAPTER_MS = 3_000
const RATE_KEY = "thalia.audiobook.rate"
const SLEEP_FADE_MS = 8_000

const clock = (ms) => {
  const s = Math.max(0, Math.floor(ms / 1000))
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  const pad = (n) => String(n).padStart(2, "0")
  return h > 0 ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`
}

const left = (ms) => {
  const minutes = Math.round(ms / 60_000)
  const h = Math.floor(minutes / 60)
  return h > 0 ? `${h}h ${minutes % 60}m left` : `${minutes}m left`
}

const rateLabel = (rate) => `${Number(rate.toFixed(2))}×`

export default {
  mounted() {
    this.book = JSON.parse(this.el.dataset.book)
    const $ = (id) => this.el.querySelector(`#${id}`)
    this.ui = {
      audio: $("listen-audio"),
      toggle: $("listen-toggle"),
      seek: $("listen-seek"),
      elapsed: $("listen-elapsed"),
      remaining: $("listen-remaining"),
      bookLeft: $("listen-book-left"),
      chapter: $("listen-chapter"),
      status: $("listen-status"),
      speed: $("listen-speed"),
      speedMenu: $("listen-speed-menu"),
      sleep: $("listen-sleep"),
      sleepLabel: $("listen-sleep-label"),
      sleepMenu: $("listen-sleep-menu"),
      chapters: [...this.el.querySelectorAll("[data-chapter]")],
    }

    this.part = null // index of the part loaded
    this.engine = null
    this.session = null
    this.loading = null // the load in flight, so a newer one can supersede it
    this.seeking = false
    this.sleep = null // {kind: "time", at} | {kind: "chapter", endMs}
    this.lastReport = 0
    this.currentChapter = -1
    this.cleanups = []

    const audio = this.ui.audio
    this.rate = Number(localStorage.getItem(RATE_KEY)) || 1
    const listen = (target, event, fn, opts) => {
      target.addEventListener(event, fn, opts)
      this.cleanups.push(() => target.removeEventListener(event, fn, opts))
    }

    listen(audio, "timeupdate", () => this.tick())
    listen(audio, "play", () => this.render())
    listen(audio, "pause", () => {
      this.render()
      this.report()
    })
    listen(audio, "ended", () => this.partEnded())
    listen(audio, "loadedmetadata", () => {
      audio.defaultPlaybackRate = this.rate
      audio.playbackRate = this.rate
    })
    listen(audio, "error", () => this.failed())

    listen(this.ui.toggle, "click", () => this.togglePlay())
    listen($("listen-back"), "click", () => this.skip(-BACK_MS))
    listen($("listen-forward"), "click", () => this.skip(FORWARD_MS))
    listen($("listen-prev"), "click", () => this.previousChapter())
    listen($("listen-next"), "click", () => this.nextChapter())

    listen(this.ui.seek, "input", () => {
      this.seeking = true
      const {start, end} = this.chapterBounds()
      const at = start + ((end - start) * this.ui.seek.value) / 1000
      this.ui.elapsed.textContent = clock(at - start)
      this.ui.remaining.textContent = `-${clock(end - at)}`
    })
    listen(this.ui.seek, "change", () => {
      const {start, end} = this.chapterBounds()
      this.seeking = false
      this.seekTo(start + ((end - start) * this.ui.seek.value) / 1000)
    })

    this.ui.chapters.forEach((button) =>
      listen(button, "click", () => this.seekTo(this.book.chapters[Number(button.dataset.chapter)].startMs, true)),
    )

    this.menu(this.ui.speed, this.ui.speedMenu, (item) => this.setRate(Number(item.dataset.rate)), listen)
    this.menu(this.ui.sleep, this.ui.sleepMenu, (item) => this.setSleep(item.dataset.sleep), listen)

    listen(window, "keydown", (e) => this.key(e))
    listen(window, "pagehide", () => this.report(true))
    listen(document, "visibilitychange", () => document.visibilityState === "hidden" && this.report(true))

    this.setRate(this.rate)
    this.setupMediaSession()
    this.position = Math.min(this.book.startMs, this.book.durationMs)
    // Finished last time: start again from the top.
    if (this.position >= this.book.durationMs - 1000) this.position = 0
    this.load(this.position, false)
    this.render()
  },

  destroyed() {
    this.report(true)
    clearInterval(this.sleepTimer)
    this.cleanups.forEach((fn) => fn())
    this.engine?.destroy()
    if (this.session) endSession(this.session, true)
    if ("mediaSession" in navigator) navigator.mediaSession.metadata = null
  },

  // --- timeline -----------------------------------------------------------------------------

  partAt(ms) {
    const parts = this.book.parts
    const index = parts.findIndex((p) => ms < p.startMs + p.durationMs)
    return index === -1 ? parts.length - 1 : index
  },

  chapterAt(ms) {
    const chapters = this.book.chapters
    for (let i = chapters.length - 1; i >= 0; i--) if (ms >= chapters[i].startMs) return i
    return 0
  },

  chapterBounds() {
    const chapter = this.book.chapters[this.currentChapter]
    return chapter ? {start: chapter.startMs, end: chapter.endMs} : {start: 0, end: this.book.durationMs}
  },

  // Where the book is: the loaded part's start plus the audio's time in it.
  now() {
    if (this.part === null || this.loading) return this.position
    return this.book.parts[this.part].startMs + this.ui.audio.currentTime * 1000
  },

  // --- loading parts ------------------------------------------------------------------------

  async load(ms, autoplay, forceStream = false) {
    const index = this.partAt(ms)
    const part = this.book.parts[index]
    const offsetMs = Math.max(0, ms - part.startMs)
    const load = Symbol()
    this.loading = load
    this.position = ms
    this.setStatus(null)
    this.ui.toggle.disabled = true

    this.engine?.destroy()
    this.engine = null
    if (this.session) endSession(this.session)
    this.session = null

    try {
      let playback
      const direct = !forceStream && part.mimeType && this.ui.audio.canPlayType(part.mimeType) !== ""
      if (direct) {
        playback = {method: "DIRECT", url: `/api/v1/files/${part.fileId}/stream`}
      } else {
        const device = await detectDevice(true)
        playback = await startPlayback(this.book.itemId, {device, fileId: part.fileId, startMs: Math.round(offsetMs)})
        if (this.loading !== load) return playback.session && endSession(playback.session)
        if (playback.method === "UNPLAYABLE") {
          throw new Error(`This part can't be played here: ${(playback.reasons ?? []).join("; ")}`)
        }
        this.session = playback.session
      }

      this.part = index
      this.direct = direct
      this.engine = attach(this.ui.audio, playback, offsetMs / 1000, (reason) => this.setStatus(reason))
      this.ui.audio.defaultPlaybackRate = this.rate
      this.ui.audio.playbackRate = this.rate
      this.loading = null
      if (autoplay) await this.play()
    } catch (err) {
      if (this.loading !== load) return
      this.loading = null
      console.error("[audiobook] loading a part failed:", err)
      this.setStatus(err.message)
    } finally {
      if (this.loading === null) this.ui.toggle.disabled = false
      this.render()
    }
  },

  // A part the browser said it plays didn't: stream it instead, once.
  failed() {
    if (this.loading || this.part === null) return
    const message = this.ui.audio.error?.message
    if (this.direct) {
      console.warn(`[audiobook] playing part ${this.part} as a file failed (${message}); streaming it`)
      this.load(this.now(), !this.ui.audio.paused || this.wantsPlay, true)
    } else {
      this.setStatus(`Playback failed${message ? `: ${message}` : ""}`)
    }
  },

  partEnded() {
    if (this.part < this.book.parts.length - 1) {
      this.load(this.book.parts[this.part + 1].startMs, true)
    } else {
      this.position = this.book.durationMs
      this.report()
      this.render()
    }
  },

  // --- controls -----------------------------------------------------------------------------

  async play() {
    this.wantsPlay = true
    try {
      await this.ui.audio.play()
    } catch (err) {
      // Autoplay refused, or a load replaced this one: the button still works.
      if (err.name !== "AbortError") console.warn("[audiobook] play():", err.message)
    }
  },

  togglePlay() {
    if (this.loading) return
    if (this.ui.audio.paused) {
      if (this.now() >= this.book.durationMs - 500) return this.seekTo(0, true)
      this.play()
    } else {
      this.wantsPlay = false
      this.ui.audio.pause()
    }
  },

  seekTo(ms, autoplay) {
    ms = Math.min(Math.max(0, ms), Math.max(0, this.book.durationMs - 250))
    const play = autoplay ?? !this.ui.audio.paused
    const index = this.partAt(ms)
    if (index === this.part && !this.loading) {
      this.ui.audio.currentTime = (ms - this.book.parts[index].startMs) / 1000
      if (play && this.ui.audio.paused) this.play()
      this.position = ms
      this.tick(true)
    } else {
      this.load(ms, play)
    }
  },

  skip(deltaMs) {
    this.seekTo(this.now() + deltaMs)
  },

  previousChapter() {
    const now = this.now()
    const index = this.chapterAt(now)
    const chapter = this.book.chapters[index]
    const target = now - chapter.startMs > RESTART_CHAPTER_MS || index === 0 ? chapter : this.book.chapters[index - 1]
    this.seekTo(target.startMs)
  },

  nextChapter() {
    const next = this.book.chapters[this.chapterAt(this.now()) + 1]
    if (next) this.seekTo(next.startMs)
  },

  setRate(rate) {
    this.rate = rate
    localStorage.setItem(RATE_KEY, String(rate))
    this.ui.audio.defaultPlaybackRate = rate
    this.ui.audio.playbackRate = rate
    this.ui.speed.textContent = rateLabel(rate)
    this.ui.speedMenu.querySelectorAll("[data-rate]").forEach((b) =>
      b.setAttribute("aria-checked", String(Number(b.dataset.rate) === rate)),
    )
  },

  setSleep(value) {
    clearInterval(this.sleepTimer)
    this.ui.audio.volume = 1
    if (value === "off") {
      this.sleep = null
    } else if (value === "chapter") {
      this.sleep = {kind: "chapter", endMs: this.chapterBounds().end}
    } else {
      this.sleep = {kind: "time", at: Date.now() + Number(value) * 60_000}
      this.sleepTimer = setInterval(() => this.sleepTick(), 1000)
    }
    this.renderSleep()
  },

  sleepTick() {
    if (this.sleep?.kind !== "time") return
    const remaining = this.sleep.at - Date.now()
    // Counts down while paused too, like a bedside timer.
    if (remaining <= 0) return this.fallAsleep()
    if (remaining < SLEEP_FADE_MS && !this.ui.audio.paused) this.ui.audio.volume = remaining / SLEEP_FADE_MS
    this.renderSleep()
  },

  fallAsleep() {
    clearInterval(this.sleepTimer)
    this.sleep = null
    this.wantsPlay = false
    this.ui.audio.pause()
    this.ui.audio.volume = 1
    this.renderSleep()
  },

  menu(button, list, choose, listen) {
    listen(button, "click", (e) => {
      e.stopPropagation()
      const open = list.classList.contains("hidden")
      this.el.querySelectorAll("[role=menu]").forEach((m) => m.classList.add("hidden"))
      list.classList.toggle("hidden", !open)
    })
    list.querySelectorAll("button").forEach((item) =>
      listen(item, "click", () => {
        choose(item)
        list.classList.add("hidden")
      }),
    )
    listen(document, "click", (e) => {
      if (!list.contains(e.target)) list.classList.add("hidden")
    })
  },

  key(e) {
    if (e.target.closest("input, textarea, select, [contenteditable]") || e.metaKey || e.ctrlKey || e.altKey) return
    const actions = {
      " ": () => this.togglePlay(),
      k: () => this.togglePlay(),
      ArrowLeft: () => this.skip(-BACK_MS),
      j: () => this.skip(-BACK_MS),
      ArrowRight: () => this.skip(FORWARD_MS),
      l: () => this.skip(FORWARD_MS),
      PageUp: () => this.previousChapter(),
      PageDown: () => this.nextChapter(),
    }
    const action = actions[e.key]
    if (action) {
      e.preventDefault()
      action()
    }
  },

  // --- progress -----------------------------------------------------------------------------

  report(keepalive = false) {
    const ms = this.now()
    if (!Number.isFinite(ms)) return
    this.lastReport = Date.now()
    reportProgress(this.book.itemId, ms, keepalive)
  },

  tick(force = false) {
    if (this.loading) return
    const now = this.now()
    this.position = now
    if (!this.ui.audio.paused && Date.now() - this.lastReport > REPORT_EVERY_MS) this.report()
    if (this.sleep?.kind === "chapter" && now >= this.sleep.endMs - 250) this.fallAsleep()
    this.renderTime(now, force)
  },

  // --- rendering ----------------------------------------------------------------------------

  render() {
    const playing = !this.ui.audio.paused
    this.ui.toggle.querySelector("[data-icon=play]").classList.toggle("hidden", playing)
    this.ui.toggle.querySelector("[data-icon=pause]").classList.toggle("hidden", !playing)
    this.ui.toggle.setAttribute("aria-label", playing ? "Pause" : "Play")
    if ("mediaSession" in navigator) navigator.mediaSession.playbackState = playing ? "playing" : "paused"
    this.renderTime(this.now(), true)
  },

  renderTime(now, force) {
    const index = this.chapterAt(now)
    if (index !== this.currentChapter || force) this.renderChapter(index)
    const {start, end} = this.chapterBounds()
    if (!this.seeking) {
      this.ui.seek.value = end > start ? Math.round(((now - start) / (end - start)) * 1000) : 0
      this.ui.elapsed.textContent = clock(now - start)
      this.ui.remaining.textContent = `-${clock((end - now) / this.rate)}`
    }
    const remaining = (this.book.durationMs - now) / this.rate
    const percent = this.book.durationMs > 0 ? Math.floor((now / this.book.durationMs) * 100) : 0
    this.ui.bookLeft.textContent = `${left(remaining)} · ${percent}%`
    this.ui.seek.style.setProperty("--fill", `${this.ui.seek.value / 10}%`)

    if ("mediaSession" in navigator && navigator.mediaSession.setPositionState && end > start) {
      try {
        navigator.mediaSession.setPositionState({
          duration: (end - start) / 1000,
          position: Math.min(Math.max(0, now - start), end - start) / 1000,
          playbackRate: this.rate,
        })
      } catch {
        // A position outside the duration while a part loads: next tick fixes it.
      }
    }
  },

  renderChapter(index) {
    const changed = index !== this.currentChapter
    this.currentChapter = index
    const chapter = this.book.chapters[index]
    this.ui.chapter.textContent = chapter
      ? `Chapter ${index + 1} of ${this.book.chapters.length} · ${chapter.title}`
      : " "
    this.ui.chapters.forEach((button, i) => {
      button.dataset.state = i < index ? "done" : i === index ? "current" : "ahead"
      if (i === index) button.setAttribute("aria-current", "true")
      else button.removeAttribute("aria-current")
    })
    if (changed) {
      this.ui.chapters[index]?.scrollIntoView({block: "nearest", behavior: "smooth"})
      this.updateMediaMetadata()
    }
  },

  renderSleep() {
    const sleep = this.sleep
    let label = "Sleep"
    if (sleep?.kind === "chapter") label = "End of chapter"
    if (sleep?.kind === "time") label = clock(Math.max(0, sleep.at - Date.now()))
    this.ui.sleepLabel.textContent = label
    this.ui.sleep.classList.toggle("text-accent", !!sleep)
    this.ui.sleep.classList.toggle("border-accent", !!sleep)
  },

  setStatus(message) {
    this.ui.status.textContent = message ?? ""
    this.ui.status.classList.toggle("hidden", !message)
    this.ui.status.classList.toggle("grid", !!message)
  },

  // --- the system's media controls (lock screen, headphones, keyboard media keys) ----------

  setupMediaSession() {
    if (!("mediaSession" in navigator)) return
    const handlers = {
      play: () => this.play(),
      pause: () => {
        this.wantsPlay = false
        this.ui.audio.pause()
      },
      seekbackward: (d) => this.skip(-(d.seekOffset ? d.seekOffset * 1000 : BACK_MS)),
      seekforward: (d) => this.skip(d.seekOffset ? d.seekOffset * 1000 : FORWARD_MS),
      previoustrack: () => this.previousChapter(),
      nexttrack: () => this.nextChapter(),
      seekto: (d) => this.seekTo(this.chapterBounds().start + d.seekTime * 1000),
    }
    for (const [action, handler] of Object.entries(handlers)) {
      try {
        navigator.mediaSession.setActionHandler(action, handler)
      } catch {
        // Not supported by this browser.
      }
    }
    this.updateMediaMetadata()
  },

  updateMediaMetadata() {
    if (!("mediaSession" in navigator) || typeof MediaMetadata === "undefined") return
    const chapter = this.book.chapters[this.currentChapter]
    navigator.mediaSession.metadata = new MediaMetadata({
      title: chapter?.title ?? this.book.title,
      artist: this.book.author ?? "",
      album: this.book.title,
      artwork: this.book.cover ? [{src: this.book.cover, sizes: "512x512"}] : [],
    })
  },
}
