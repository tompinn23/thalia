// The web player: a <video> with its own controls, over the JSON API.
//
// It asks the server how to play the item on this browser (POST /api/v1/items/:id/playback
// with the probed `device`), plays the answer (engine.js), draws text subtitles with libass
// (subtitles.js), and asks again whenever an audio or subtitle choice needs the server: another
// audio track, a picture subtitle to burn in, or a seek past what a transcode has written.
// Progress goes to PUT /api/v1/items/:id/progress while playing, on pause and on leaving.
import {NO_SUBTITLE, endSession, getFiles, getSegments, getTrickplay, reportProgress, startPlayback} from "./api"
import {detectDevice, learnFromFailure} from "./device"
import {attach, playlistEnd} from "./engine"
import {audioLabel, formatTime, isImageSubtitle, subtitleLabel} from "./format"
import {h, ICONS} from "./dom"
import {delayStepper, formatDelay, menu, statsPanel} from "./panels"
import {createSeekBar} from "./seekbar"
import {SubtitleRenderer, canRenderSubtitles} from "./subtitles"

const PROGRESS_INTERVAL_MS = 15_000
const AUTOPLAY_SECONDS = 5
const HIDE_CONTROLS_MS = 3000
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2]
const SUBTITLE_SIZES = [
  {value: 0.75, label: "Small"},
  {value: 1, label: "Normal"},
  {value: 1.25, label: "Large"},
  {value: 1.5, label: "Larger"},
  {value: 2, label: "Huge"},
]

// Per-viewer preferences.
const prefs = {
  get: (key) => localStorage.getItem(`thalia.player.${key}`),
  set: (key, value) => localStorage.setItem(`thalia.player.${key}`, value),
}

const audioOf = (f) => f?.streams.filter((s) => s.type === "audio") ?? []
const subtitlesOf = (f) => f?.streams.filter((s) => s.type === "subtitle") ?? []
const videoOf = (f) => f?.streams.find((s) => s.type === "video" && !s.isAttachedPic)
/** The track a browser plays from a plain file: the default one, else the first. */
const defaultAudio = (f) => {
  const audio = audioOf(f)
  return (audio.find((s) => s.isDefault) ?? audio[0])?.streamIndex
}
const samePath = (a, b) => !!a && !!b && a.split("?")[0] === b.split("?")[0]

/**
 * Builds the player inside `root` and starts playing. `item` is {id, startMs, durationMs,
 * title, subtitle, poster, backPath, next: {label, art} | null}; `onNext` moves on to the next
 * episode. Returns {destroy}, which answers with a promise of the position being saved, if it was.
 */
export function createPlayer(root, item, onNext) {
  // ---------------------------------------------------------------- state
  const s = {
    phase: "loading", // loading | ready | unplayable | error
    message: "",
    files: [],
    playback: undefined,
    device: undefined,
    engine: undefined,
    waiting: true,
    audioIndex: null,
    subtitleIndex: null,
    subtitleNote: undefined,
    subtitleDelivery: "",
    /** Whether the subtitle is drawn here, so it can be delayed; burned-in ones can't. */
    subtitleDrawn: false,
    subtitleDelay: 0,
    subtitleScale: SUBTITLE_SIZES.find((o) => o.value === Number(prefs.get("subtitleScale")))?.value ?? 1,
    segments: [],
    trickplay: null,
    segmentsFor: undefined,
    menu: null,
    scrub: undefined,
    controlsShown: true,
    needsGesture: false,
    countdown: undefined,
    showRemaining: false,
    buffered: [],
  }
  let generation = 0
  let switching = false
  let fellBackFromDirect = false
  let learnedRetries = 0
  let renderer
  let left = false
  let lastReported = -1
  let hideTimer
  let countdownTimer
  let toastTimer
  let stats
  let stepper

  // ---------------------------------------------------------------- DOM
  const video = h("video", {class: "player__video", playsinline: true, preload: "auto", poster: item.poster})
  const surface = h("div", {class: "player__surface"})
  const spinner = h("div", {class: "player__spinner", role: "status", "aria-label": "Loading"})
  const bigPlay = h("button", {type: "button", id: "player-big-play", class: "player__big-play", "aria-label": "Play", html: ICONS.play})
  const messageTitle = h("h2")
  const messageText = h("p")
  const retry = h("button", {type: "button", id: "player-retry", class: "player__action player__action--primary"}, "Try again")
  const message = h("div", {id: "player-message", class: "player__message", role: "alert"}, messageTitle, messageText, retry)
  const skip = h("button", {type: "button", id: "player-skip", class: "player__skip"})
  const toastText = h("span")
  const toast = h("div", {class: "player__toast", role: "status", hidden: true}, toastText)

  const nextEyebrow = h("p", {class: "player__next-eyebrow"})
  const nextPanel = item.next
    ? h(
        "div",
        {id: "player-next", class: "player__next", role: "alert", hidden: true},
        item.next.art && h("img", {class: "player__next-art", src: item.next.art, alt: ""}),
        h(
          "div",
          {class: "player__next-text"},
          nextEyebrow,
          h("p", {class: "player__next-title"}, item.next.label),
          h(
            "div",
            {class: "player__next-actions"},
            h("button", {type: "button", id: "player-next-now", class: "player__action player__action--primary", onClick: () => playNext()}, "Play now"),
            h("button", {type: "button", id: "player-next-cancel", class: "player__action", onClick: () => cancelCountdown()}, "Cancel"),
          ),
        ),
        h("div", {class: "player__next-bar", style: {"animation-duration": `${AUTOPLAY_SECONDS}s`}}),
      )
    : null

  const iconButton = (id, onClick, optional = false) =>
    h("button", {
      type: "button",
      id,
      class: optional ? "player__button player__button--optional" : "player__button",
      onClick: (e) => {
        e.stopPropagation()
        onClick()
      },
    })
  const label = (button, text, icon) => {
    button.setAttribute("aria-label", text)
    button.title = text
    if (button.dataset.icon !== icon) {
      button.innerHTML = icon
      button.dataset.icon = icon
    }
  }

  const back = h("a", {id: "player-back", class: "player__button", href: item.backPath, "aria-label": "Back", title: "Back", html: ICONS.back})
  const top = h(
    "div",
    {class: "player__top"},
    back,
    h(
      "div",
      {class: "player__titles"},
      h("h1", {class: "player__title"}, item.title),
      item.subtitle && h("p", {class: "player__subtitle"}, item.subtitle),
    ),
  )

  const playButton = iconButton("player-play", () => togglePlay())
  const rewindButton = iconButton("player-rewind", () => seek(video.currentTime - 10), true)
  const forwardButton = iconButton("player-forward", () => seek(video.currentTime + 10), true)
  const muteButton = iconButton("player-mute", () => (video.muted = !video.muted))
  const volumeSlider = h("input", {
    id: "player-volume",
    class: "player__volume-slider",
    type: "range",
    min: "0",
    max: "1",
    step: "0.01",
    "aria-label": "Volume",
    onInput: (e) => setVolume(Number(e.currentTarget.value)),
  })
  const timeCurrent = h("span")
  const timeTotal = h("span", {class: "player__time-total"})
  const timeButton = h(
    "button",
    {
      type: "button",
      id: "player-time",
      class: "player__time",
      title: "Show time left",
      onClick: (e) => {
        e.stopPropagation()
        s.showRemaining = !s.showRemaining
        sync()
      },
    },
    timeCurrent,
    timeTotal,
  )
  const subtitlesButton = iconButton("player-subtitles", () => toggleMenu("subtitles"))
  const sizeButton = iconButton("player-subtitle-size", () => toggleMenu("subtitleSize"), true)
  const audioButton = iconButton("player-audio", () => toggleMenu("audio"))
  const speedButton = iconButton("player-speed", () => toggleMenu("speed"), true)
  const statsButton = iconButton("player-stats-button", () => toggleMenu("stats"))
  const pipButton = iconButton("player-pip", () => togglePip(), true)
  const fullscreenButton = iconButton("player-fullscreen", () => toggleFullscreen())
  label(rewindButton, "Back 10 seconds (j)", ICONS.rewind)
  label(forwardButton, "Forward 10 seconds (l)", ICONS.forward)
  label(sizeButton, "Subtitle size", ICONS.textSize)
  label(audioButton, "Audio", ICONS.audio)
  label(speedButton, "Playback speed", ICONS.speed)
  label(statsButton, "Stats (i)", ICONS.stats)
  label(pipButton, "Picture in picture", ICONS.pip)
  pipButton.hidden = !document.pictureInPictureEnabled

  const seekBar = createSeekBar({
    onSeek: (t) => seek(t),
    onScrub: (t) => {
      s.scrub = t
      sync()
    },
  })
  const popover = h("div", {class: "player__popover"})
  const bottom = h(
    "div",
    {class: "player__bottom", onClick: (e) => e.stopPropagation()},
    seekBar.el,
    h(
      "div",
      {class: "player__bar"},
      h(
        "div",
        {class: "player__group"},
        playButton,
        rewindButton,
        forwardButton,
        h("div", {class: "player__volume"}, muteButton, volumeSlider),
        timeButton,
      ),
      h(
        "div",
        {class: "player__group player__group--end"},
        subtitlesButton,
        sizeButton,
        audioButton,
        speedButton,
        statsButton,
        pipButton,
        fullscreenButton,
      ),
    ),
    popover,
  )

  // JASSUB puts its subtitle canvas right after the <video>.
  root.replaceChildren(video, surface, spinner, ...(nextPanel ? [nextPanel] : []), bigPlay, message, skip, toast, top, bottom)

  // ---------------------------------------------------------------- derived
  const file = () => s.files.find((f) => f.id === s.playback?.fileId) ?? s.files[0]
  const audioTracks = () => audioOf(file())
  const subtitleTracks = () => subtitlesOf(file())
  const selectedAudio = () => {
    const index = s.audioIndex ?? defaultAudio(file())
    return audioTracks().find((t) => t.streamIndex === index)
  }
  const selectedSubtitle = () => subtitleTracks().find((t) => t.streamIndex === s.subtitleIndex)
  const duration = () => {
    const known = (file()?.durationMs ?? item.durationMs ?? 0) / 1000
    if (known > 0) return known
    return Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 0
  }
  const activeSegment = () => {
    if (s.phase !== "ready") return undefined
    const ms = video.currentTime * 1000
    return s.segments.find((seg) => ms >= seg.startMs && ms < seg.endMs - 1000)
  }
  const controlsVisible = () => s.controlsShown || video.paused || s.menu !== null || s.scrub !== undefined || s.phase !== "ready"

  // ---------------------------------------------------------------- view
  const SKIP_LABELS = {intro: "Skip intro", credits: "Skip credits", recap: "Skip recap"}

  function sync() {
    const paused = video.paused
    root.classList.toggle("player--idle", !controlsVisible())
    spinner.hidden = !(s.waiting && (s.phase === "loading" || s.phase === "ready"))
    bigPlay.hidden = !(s.phase === "ready" && (s.needsGesture || (paused && !s.waiting)))

    message.hidden = s.phase === "loading" || s.phase === "ready"
    messageTitle.textContent = s.phase === "unplayable" ? "Can't play this here" : "Playback stopped"
    messageText.textContent = s.message

    const segment = activeSegment()
    skip.hidden = !segment
    if (segment) skip.textContent = SKIP_LABELS[segment.type]

    label(playButton, paused ? "Play (k)" : "Pause (k)", paused ? ICONS.play : ICONS.pause)
    const level = video.muted ? 0 : video.volume
    label(muteButton, video.muted ? "Unmute (m)" : "Mute (m)", ICONS.volume(video.volume, video.muted))
    volumeSlider.value = String(level)
    volumeSlider.style.setProperty("--level", `${level * 100}%`)

    const shown = s.scrub ?? video.currentTime
    timeCurrent.textContent = s.showRemaining ? `-${formatTime(duration() - shown)}` : formatTime(shown)
    timeTotal.textContent = ` / ${formatTime(duration())}`

    const hasSubtitles = subtitleTracks().length > 0
    subtitlesButton.hidden = !hasSubtitles
    sizeButton.hidden = !hasSubtitles
    label(subtitlesButton, "Subtitles (c)", ICONS.subtitles(s.subtitleIndex != null))
    audioButton.hidden = audioTracks().length < 2
    const fullscreen = !!document.fullscreenElement
    label(fullscreenButton, fullscreen ? "Exit full screen (f)" : "Full screen (f)", ICONS.fullscreen(fullscreen))
    for (const [button, name] of [
      [subtitlesButton, "subtitles"],
      [sizeButton, "subtitleSize"],
      [audioButton, "audio"],
      [speedButton, "speed"],
      [statsButton, "stats"],
    ]) {
      button.setAttribute("aria-expanded", String(s.menu === name))
    }

    if (nextPanel) {
      nextPanel.hidden = s.countdown === undefined
      nextEyebrow.textContent = `Next episode in ${s.countdown}`
    }

    seekBar.update({
      current: video.currentTime,
      duration: duration(),
      buffered: s.buffered,
      segments: s.segments,
      trickplay: s.trickplay,
    })
  }

  function showToast(text, ms = 6000) {
    toastText.textContent = text
    toast.hidden = false
    clearTimeout(toastTimer)
    toastTimer = setTimeout(() => (toast.hidden = true), ms)
  }

  // ---------------------------------------------------------------- menus
  function statsProps() {
    return {
      video,
      playback: s.playback,
      engine: s.engine,
      file: file(),
      videoStream: videoOf(file()),
      audioStream: selectedAudio(),
      subtitleStream: selectedSubtitle(),
      subtitleDelivery: s.subtitleDelivery,
      device: s.device,
    }
  }

  function renderMenu() {
    stats = undefined
    stepper = undefined
    const close = () => setMenu(null)
    let panel
    switch (s.menu) {
      case null:
        popover.replaceChildren()
        return
      case "subtitles":
        if (s.subtitleDrawn) {
          stepper = delayStepper({value: s.subtitleDelay, onStep: delaySubtitles, onReset: () => setSubtitleDelay(0)})
        }
        panel = menu({
          id: "player-subtitle-menu",
          title: "Subtitles",
          selected: s.subtitleIndex,
          onSelect: selectSubtitle,
          onClose: close,
          note: s.subtitleNote,
          footer: stepper?.el,
          options: [{value: null, label: "Off"}, ...subtitleTracks().map((t) => ({value: t.streamIndex, ...subtitleLabel(t)}))],
        })
        break
      case "subtitleSize":
        panel = menu({
          id: "player-subtitle-size-menu",
          title: "Subtitle size",
          selected: s.subtitleScale,
          onSelect: (scale) => {
            s.subtitleScale = scale
            prefs.set("subtitleScale", String(scale))
            renderer?.setScale(scale)
            setMenu(null)
          },
          onClose: close,
          options: SUBTITLE_SIZES,
          note: "Text subtitles only. Picture subtitles, and ones burned in while transcoding, keep their size.",
        })
        break
      case "audio":
        panel = menu({
          id: "player-audio-menu",
          title: "Audio",
          selected: selectedAudio()?.streamIndex,
          onSelect: selectAudio,
          onClose: close,
          options: audioTracks().map((t) => ({value: t.streamIndex, ...audioLabel(t)})),
        })
        break
      case "speed":
        panel = menu({
          id: "player-speed-menu",
          title: "Speed",
          selected: video.playbackRate,
          onSelect: (rate) => {
            video.playbackRate = rate
            setMenu(null)
          },
          onClose: close,
          options: SPEEDS.map((r) => ({value: r, label: r === 1 ? "Normal" : `${r}×`})),
        })
        break
      case "stats":
        stats = statsPanel(statsProps(), close)
        popover.replaceChildren(stats.el)
        return
    }
    popover.replaceChildren(panel.el)
    panel.focus()
  }

  function setMenu(name) {
    s.menu = name
    renderMenu()
    sync()
  }

  const toggleMenu = (name) => setMenu(s.menu === name ? null : name)

  // ---------------------------------------------------------------- playback
  function play() {
    video.play().then(
      () => {
        s.needsGesture = false
        sync()
      },
      (err) => {
        // A switch to another source interrupted this play(); the new source plays itself.
        if (err.name === "AbortError") return
        // Autoplay refused until the viewer interacts: the big play button asks them to.
        if (err.name !== "NotAllowedError") throw err
        s.needsGesture = true
        sync()
      },
    )
  }

  function fail(err) {
    console.error("[player]", err)
    s.waiting = false
    s.message = err instanceof Error ? err.message : String(err)
    s.phase = "error"
    sync()
  }

  /**
   * Asks the server how to play the item with these tracks, from `at` seconds, and switches to
   * it. A direct-played file that keeps its URL keeps playing (only the subtitles change);
   * anything else re-attaches the <video>. `audio` null and `subtitle` undefined: as the
   * account's settings say; `subtitle` null: none. `resume`: play once attached even though the
   * <video> is paused (after a failure it always is).
   */
  async function start({at, audio, subtitle, forceStream = false, resume = false}) {
    const gen = ++generation
    const before = s.playback
    switching = true
    s.waiting = true
    sync()
    let res
    try {
      s.device = await detectDevice(forceStream)
      res = await startPlayback(item.id, {
        fileId: before?.fileId ?? null,
        audioStream: audio,
        subtitleStream: subtitle === undefined ? null : (subtitle ?? NO_SUBTITLE),
        startMs: Math.round(at * 1000),
        device: s.device,
      })
    } catch (err) {
      if (gen === generation) {
        switching = false
        fail(err)
      }
      return
    }
    if (gen !== generation) {
      if (res.session) endSession(res.session)
      return
    }
    if (res.method === "UNPLAYABLE" || !res.url) {
      switching = false
      s.waiting = false
      s.message = res.reasons.join(" · ") || "The server can't play this on this browser."
      s.phase = "unplayable"
      sync()
      return
    }

    const target = s.files.find((f) => f.id === res.fileId)
    const chosenAudio = audio ?? res.audioStream ?? null
    const chosenSubtitle = subtitle === undefined ? (res.subtitle?.streamIndex ?? null) : subtitle
    // A browser always plays a plain file's default audio track: for another, have the server
    // remux with the one asked for.
    if (res.method === "DIRECT" && !forceStream && chosenAudio != null && chosenAudio !== defaultAudio(target)) {
      if (res.session) endSession(res.session)
      return start({at, audio: chosenAudio, subtitle: chosenSubtitle, forceStream: true, resume})
    }

    const keep = s.engine && before?.method === "DIRECT" && res.method === "DIRECT" && samePath(before.url, res.url)
    if (keep) {
      s.playback = res
    } else {
      const shouldPlay = resume || !before || !video.paused
      s.engine?.destroy()
      s.engine = undefined
      if (before?.session && before.session !== res.session) endSession(before.session)
      s.playback = res
      try {
        s.engine = attach(video, res, at, onFatal)
      } catch (err) {
        switching = false
        fail(err)
        return
      }
      if (shouldPlay) play()
    }

    s.audioIndex = chosenAudio
    s.subtitleIndex = chosenSubtitle
    s.phase = "ready"
    switching = false
    loadFileExtras(res.fileId)
    sync()
    await applySubtitles(res, chosenSubtitle, target)
  }

  /** Segments and trickplay for the file being played, once per file. */
  function loadFileExtras(fileId) {
    if (s.segmentsFor === fileId) return
    s.segmentsFor = fileId
    getSegments(fileId).then(
      (segments) => {
        s.segments = segments
        sync()
      },
      (err) => console.warn(`[player] segments of file ${fileId}:`, err),
    )
    getTrickplay(fileId).then(
      (trickplay) => {
        s.trickplay = trickplay
        sync()
      },
      (err) => console.warn(`[player] trickplay of file ${fileId}:`, err),
    )
  }

  /**
   * Shows the subtitle as the server decided (`subtitle.delivery`): a file beside the video
   * (EXTERNAL, or CONVERT from a format not listed) is drawn here with libass; BURN is already
   * painted into the video; NONE can't be shown on this browser.
   */
  async function applySubtitles(res, index, f) {
    const sub = index == null ? null : res.subtitle
    s.subtitleDrawn = false
    if (!sub) {
      s.subtitleNote = undefined
      s.subtitleDelivery = ""
      await renderer?.hide()
      return
    }
    const stream = f?.streams.find((t) => t.streamIndex === sub.streamIndex)

    if (sub.delivery === "BURN") {
      await renderer?.hide()
      s.subtitleDelivery = "burned in by the server (transcode)"
      s.subtitleNote = undefined
      return
    }
    if (sub.delivery === "NONE" || !sub.url) {
      await renderer?.hide()
      s.subtitleDelivery = "not shown"
      s.subtitleNote =
        res.reasons.find((r) => r.startsWith("subtitle")) ??
        (stream && isImageSubtitle(stream)
          ? "This is a picture subtitle, and the server didn't burn it in."
          : "The server can't deliver this subtitle track to this browser.")
      return
    }
    try {
      if (!canRenderSubtitles()) throw new Error("the server sent a subtitle file, but this browser can't run libass")
      if (!renderer) {
        renderer = new SubtitleRenderer(video)
        await renderer.setScale(s.subtitleScale)
      }
      await renderer.setDelay(s.subtitleDelay)
      await renderer.show(sub.url, sub.fonts ?? [])
      s.subtitleDrawn = true
      const how = sub.delivery === "CONVERT" ? `converted to ${sub.format ?? "text"} by the server` : (sub.format ?? "text")
      const fonts = sub.fonts?.length ? `, ${sub.fonts.length} font${sub.fonts.length === 1 ? "" : "s"} from the file` : ""
      s.subtitleDelivery = `${how}, drawn with libass (WebAssembly)${fonts}`
      s.subtitleNote = undefined
    } catch (err) {
      // Another track was picked while this one loaded.
      if (err.name === "AbortError") return
      console.error("[player] subtitles:", err)
      s.subtitleDelivery = "failed"
      s.subtitleNote = `Couldn't load these subtitles: ${err.message}`
      showToast(s.subtitleNote)
    }
  }

  function onFatal(reason) {
    // A limit the probes missed (e.g. "Channel Configuration(12) is not supported"): remember
    // it for this browser and ask again, a couple of times at most.
    const lesson = learnedRetries < 2 ? learnFromFailure(reason) : undefined
    if (lesson) {
      learnedRetries++
      showToast(lesson, 8000)
      start({at: video.currentTime, audio: s.audioIndex, subtitle: s.subtitleIndex, resume: true})
      return
    }
    // The browser said it could, but couldn't: stream it instead, once.
    if (s.playback?.method === "DIRECT" && !fellBackFromDirect) {
      fellBackFromDirect = true
      showToast("Direct play failed here, so the server is streaming it instead.")
      start({at: video.currentTime, audio: s.audioIndex, subtitle: s.subtitleIndex, forceStream: true, resume: true})
      return
    }
    fail(new Error(reason))
  }

  // ---------------------------------------------------------------- progress
  function report(keepalive = false) {
    if (switching || s.phase !== "ready") return
    const ms = video.currentTime * 1000
    if (!(ms > 0)) return
    if (!keepalive && Math.abs(ms - lastReported) < 1000) return
    lastReported = ms
    return reportProgress(item.id, ms, keepalive)
  }

  /** Saves the position and stops the session: on leaving the page. */
  function leave() {
    if (left) return
    left = true
    const saved = report(true)
    if (s.playback?.session) endSession(s.playback.session, true)
    return saved
  }

  // ---------------------------------------------------------------- controls
  function poke() {
    s.controlsShown = true
    clearTimeout(hideTimer)
    hideTimer = setTimeout(() => {
      s.controlsShown = false
      sync()
    }, HIDE_CONTROLS_MS)
    sync()
  }

  function togglePlay() {
    if (s.phase !== "ready") return
    if (video.paused || video.ended) play()
    else video.pause()
  }

  function seek(seconds) {
    const t = Math.min(Math.max(0, seconds), Math.max(0, duration() - 0.5))
    const known = playlistEnd(s.engine)
    // Past what the transcode has written: start it again from there.
    if (known !== undefined && t > known && !switching) {
      start({at: t, audio: s.audioIndex, subtitle: s.subtitleIndex, resume: !video.paused})
      return
    }
    video.currentTime = t
    sync()
  }

  function setVolume(level) {
    video.volume = Math.min(1, Math.max(0, level))
    video.muted = video.volume === 0
  }

  function toggleFullscreen() {
    // The page, not the player: the next episode is a new player, and fullscreen must survive it.
    const change = document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen()
    change.catch((err) => showToast(`Full screen was refused: ${err.message}`))
  }

  function togglePip() {
    const change = document.pictureInPictureElement ? document.exitPictureInPicture() : video.requestPictureInPicture()
    change.catch((err) => showToast(`Picture in picture was refused: ${err.message}`))
  }

  function selectSubtitle(index) {
    setMenu(null)
    const before = selectedSubtitle()
    prefs.set("subtitleLanguage", index == null ? "off" : (subtitleTracks().find((t) => t.streamIndex === index)?.language ?? "und"))
    if (index === s.subtitleIndex) return
    // The delay corrects one track's timing: another starts from the file's.
    setSubtitleDelay(0)
    s.subtitleDrawn = false
    // Turning off a text subtitle needs nothing from the server.
    if (index == null && !(before && isImageSubtitle(before))) {
      s.subtitleIndex = null
      s.subtitleNote = undefined
      s.subtitleDelivery = ""
      renderer?.hide()
      sync()
      return
    }
    start({at: video.currentTime, audio: s.audioIndex, subtitle: index})
  }

  function setSubtitleDelay(seconds) {
    s.subtitleDelay = seconds
    stepper?.show(seconds)
    renderer?.setDelay(seconds).catch((err) => showToast(`Couldn't delay the subtitles: ${err.message}`))
  }

  function delaySubtitles(step) {
    if (!s.subtitleDrawn || s.subtitleIndex == null) return
    // Whole tenths, so steps don't drift.
    setSubtitleDelay(Math.round((s.subtitleDelay + step) * 10) / 10)
    showToast(`Subtitle delay ${formatDelay(s.subtitleDelay)}`, 2000)
  }

  function selectAudio(index) {
    setMenu(null)
    if (index === (s.audioIndex ?? defaultAudio(file()))) return
    start({at: video.currentTime, audio: index, subtitle: s.subtitleIndex})
  }

  /** c: subtitles off, or back on in the last language used (else the first full text track). */
  function toggleSubtitles() {
    if (s.subtitleIndex != null) return selectSubtitle(null)
    const tracks = subtitleTracks()
    const language = prefs.get("subtitleLanguage")
    // Forced tracks only cover foreign-language bits: prefer a full one, and text over pictures.
    const pick =
      tracks.find((t) => t.language === language && !t.isForced) ??
      tracks.find((t) => !t.isForced && !isImageSubtitle(t)) ??
      tracks.find((t) => !t.isForced) ??
      tracks[0]
    if (pick) selectSubtitle(pick.streamIndex)
  }

  function skipSegment() {
    const segment = activeSegment()
    if (segment) seek(segment.endMs / 1000)
  }

  // ---------------------------------------------------------------- up next
  function cancelCountdown() {
    clearInterval(countdownTimer)
    s.countdown = undefined
    sync()
  }

  function playNext() {
    cancelCountdown()
    leave()
    onNext()
  }

  function startCountdown() {
    if (!item.next) return
    s.countdown = AUTOPLAY_SECONDS
    countdownTimer = setInterval(() => {
      s.countdown -= 1
      if (s.countdown <= 0) playNext()
      else sync()
    }, 1000)
    sync()
  }

  // ---------------------------------------------------------------- media keys
  /** What the system's media keys and lock screen show and do. */
  const mediaActions = {
    play: () => play(),
    pause: () => video.pause(),
    seekbackward: (d) => seek(video.currentTime - (d.seekOffset ?? 10)),
    seekforward: (d) => seek(video.currentTime + (d.seekOffset ?? 10)),
    seekto: (d) => seek(d.seekTime),
    ...(item.next ? {nexttrack: () => playNext()} : {}),
  }

  function claimMediaKeys() {
    if (!("mediaSession" in navigator)) return
    navigator.mediaSession.metadata = new MediaMetadata({
      title: item.title,
      artist: item.subtitle ?? "",
      artwork: item.poster ? [{src: item.poster}] : [],
    })
    for (const [action, handler] of Object.entries(mediaActions)) navigator.mediaSession.setActionHandler(action, handler)
  }

  function releaseMediaKeys() {
    if (!("mediaSession" in navigator)) return
    navigator.mediaSession.metadata = null
    for (const action of Object.keys(mediaActions)) navigator.mediaSession.setActionHandler(action, null)
  }

  // ---------------------------------------------------------------- events
  function onKeydown(e) {
    const target = e.target
    if (e.altKey || e.ctrlKey || e.metaKey || target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName)) return
    if (target.tagName === "BUTTON" && (e.key === " " || e.key === "Enter")) return
    switch (e.key) {
      case " ":
      case "k":
        togglePlay()
        break
      case "ArrowLeft":
      case "j":
        seek(video.currentTime - 10)
        break
      case "ArrowRight":
      case "l":
        seek(video.currentTime + 10)
        break
      case "ArrowUp":
        setVolume(video.volume + 0.05)
        break
      case "ArrowDown":
        setVolume(video.volume - 0.05)
        break
      case "m":
        video.muted = !video.muted
        break
      case "f":
        toggleFullscreen()
        break
      case "c":
        toggleSubtitles()
        break
      case "z":
        delaySubtitles(-0.1)
        break
      case "x":
        delaySubtitles(0.1)
        break
      case "s":
        if (!activeSegment()) return
        skipSegment()
        break
      case "i":
        toggleMenu("stats")
        break
      case "Escape":
        if (s.countdown !== undefined) cancelCountdown()
        else if (s.menu) setMenu(null)
        else return
        break
      default:
        return
    }
    e.preventDefault()
    poke()
  }

  surface.addEventListener("click", (e) => {
    if (s.menu) return setMenu(null)
    // On touch, the first tap only brings the controls back.
    if (e.pointerType === "touch" && !controlsVisible()) return poke()
    togglePlay()
  })
  surface.addEventListener("dblclick", () => toggleFullscreen())
  bigPlay.addEventListener("click", () => play())
  skip.addEventListener("click", (e) => {
    e.stopPropagation()
    skipSegment()
  })
  retry.addEventListener("click", () => {
    s.phase = "loading"
    start({at: video.currentTime, audio: s.audioIndex, subtitle: s.subtitleIndex, resume: true})
  })
  back.addEventListener("click", (e) => {
    // Back where the viewer came from, scroll position and all; the link is for a fresh tab.
    if (history.length > 1) {
      e.preventDefault()
      history.back()
    }
  })
  root.addEventListener("pointermove", poke)
  root.addEventListener("pointerdown", poke)

  const videoEvents = {
    play: () => cancelCountdown(),
    pause: () => {
      report()
      sync()
    },
    playing: () => {
      s.waiting = false
      sync()
    },
    canplay: () => {
      s.waiting = false
      sync()
    },
    waiting: () => {
      s.waiting = true
      sync()
    },
    seeking: () => {
      s.waiting = true
      sync()
    },
    seeked: () => {
      s.waiting = video.readyState < 3
      sync()
    },
    timeupdate: sync,
    durationchange: sync,
    progress: () => {
      s.buffered = Array.from({length: video.buffered.length}, (_, i) => [video.buffered.start(i), video.buffered.end(i)])
      sync()
    },
    volumechange: () => {
      prefs.set("volume", String(video.volume))
      prefs.set("muted", String(video.muted))
      sync()
    },
    ended: () => {
      if (duration()) reportProgress(item.id, duration() * 1000)
      startCountdown()
      sync()
    },
    error: () => {
      if (s.engine?.kind !== "hls.js" && !switching) onFatal(video.error?.message || "The browser couldn't decode this file.")
    },
  }
  for (const [event, handler] of Object.entries(videoEvents)) video.addEventListener(event, handler)

  const statsTimer = setInterval(() => stats?.refresh(statsProps()), 1000)
  const progressTimer = setInterval(() => !video.paused && report(), PROGRESS_INTERVAL_MS)
  window.addEventListener("keydown", onKeydown)
  window.addEventListener("pagehide", leave)
  document.addEventListener("fullscreenchange", sync)
  claimMediaKeys()

  // ---------------------------------------------------------------- start
  video.volume = Math.min(1, Math.max(0, Number(prefs.get("volume") ?? 1)))
  video.muted = prefs.get("muted") === "true"
  poke()
  getFiles(item.id).then(
    (files) => {
      s.files = files
      start({at: item.startMs / 1000, audio: null, subtitle: undefined})
    },
    (err) => fail(err),
  )

  return {
    destroy() {
      const saved = leave()
      generation++
      clearInterval(progressTimer)
      clearInterval(statsTimer)
      clearInterval(countdownTimer)
      clearTimeout(hideTimer)
      clearTimeout(toastTimer)
      window.removeEventListener("keydown", onKeydown)
      window.removeEventListener("pagehide", leave)
      document.removeEventListener("fullscreenchange", sync)
      releaseMediaKeys()
      s.engine?.destroy()
      renderer?.destroy()
      return saved
    },
  }
}
