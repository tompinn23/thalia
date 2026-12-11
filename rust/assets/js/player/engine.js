// Plays a playback response in a <video>: DIRECT as a plain file, REMUX/TRANSCODE as HLS through
// hls.js, or the browser's own HLS where there is no MSE (older iOS Safari).
//
// The server's HLS playlists are VOD and cover the whole duration whatever the start, so the
// timeline is the file's own and seeking anywhere works; a seek past what ffmpeg has written
// restarts it there, which can take a few seconds, hence the generous segment timeouts.
import Hls from "../../vendor/hls.mjs"

/**
 * Attaches `playback` to `video` from `startSeconds`. Returns {kind, hls, destroy}; `onFatal`
 * gets the reason when hls.js gives up.
 */
export function attach(video, playback, startSeconds, onFatal) {
  const seekOnLoad = () => {
    if (startSeconds > 0) video.currentTime = startSeconds
  }

  if (playback.method === "DIRECT") {
    video.addEventListener("loadedmetadata", seekOnLoad, {once: true})
    video.src = playback.url
    return {kind: "direct", hls: undefined, destroy: () => detach(video, seekOnLoad)}
  }

  if (Hls.isSupported()) {
    const retry = {maxNumRetry: 6, retryDelayMs: 1000, maxRetryDelayMs: 8000}
    const hls = new Hls({
      startPosition: startSeconds,
      maxBufferLength: 30,
      maxMaxBufferLength: 120,
      backBufferLength: 60,
      fragLoadPolicy: {
        default: {maxTimeToFirstByteMs: 30_000, maxLoadTimeMs: 120_000, timeoutRetry: retry, errorRetry: retry},
      },
    })
    let recoveredMedia = false
    let networkRetries = 0
    hls.on(Hls.Events.ERROR, (_event, data) => {
      console.warn(`[player] hls.js ${data.fatal ? "fatal " : ""}${data.type}: ${data.details}`, data.error?.message ?? "", data)
      if (!data.fatal) return
      if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !recoveredMedia) {
        recoveredMedia = true
        hls.recoverMediaError()
      } else if (data.type === Hls.ErrorTypes.NETWORK_ERROR && networkRetries++ < 3) {
        hls.startLoad()
      } else {
        // The browser's own reason ("Channel Configuration(12) is not supported") says far
        // more than hls.js's ("mediaSourceRequiresReset").
        const reason = video.error?.message || data.error?.message || data.details
        onFatal(`Streaming failed: ${reason.replace(/^PipelineStatus::\w+:\s*/, "")}`)
      }
    })
    hls.loadSource(playback.url)
    hls.attachMedia(video)
    return {
      kind: "hls.js",
      hls,
      destroy: () => {
        hls.destroy()
        detach(video)
      },
    }
  }

  if (video.canPlayType("application/vnd.apple.mpegurl")) {
    video.addEventListener("loadedmetadata", seekOnLoad, {once: true})
    video.src = playback.url
    return {kind: "native HLS", hls: undefined, destroy: () => detach(video, seekOnLoad)}
  }

  throw new Error("This browser can't play HLS streams.")
}

/**
 * Where the playlist ends so far, in seconds, while the server is still writing it; undefined
 * once it's complete, or for anything but hls.js.
 */
export function playlistEnd(engine) {
  const hls = engine?.hls
  const details = hls?.levels[hls.currentLevel >= 0 ? hls.currentLevel : 0]?.details
  return details?.live ? details.fragmentEnd : undefined
}

function detach(video, listener) {
  if (listener) video.removeEventListener("loadedmetadata", listener)
  video.removeAttribute("src")
  video.load()
}
