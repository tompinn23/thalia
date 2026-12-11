// The player's calls to /api/v1, made as the signed-in browser: the session cookie
// authenticates, and `x-csrf: 1` lets writes through (see ThaliaWeb.API.Auth). URLs are asked
// for without media tokens, since every request from this page carries the cookie.

/** `subtitleStream` for "no subtitles", as opposed to leaving it out (the account's settings choose). */
export const NO_SUBTITLE = -1

export class ApiError extends Error {
  constructor(method, path, status, body) {
    super(`${method} ${path} failed (${status}): ${body.title ?? body.detail ?? JSON.stringify(body)}`)
    this.status = status
    this.title = body.title
  }
}

async function call(method, path, body, keepalive = false) {
  const res = await fetch(path, {
    method,
    credentials: "same-origin",
    keepalive,
    headers: {"x-csrf": "1", ...(body !== undefined && {"content-type": "application/json"})},
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  return res
}

async function readJson(method, path, res) {
  const text = await res.text()
  const body = text ? JSON.parse(text) : {}
  if (!res.ok) throw new ApiError(method, path, res.status, body)
  return body
}

/** GET a JSON resource, or null when it's 404 (not made yet, or none). */
async function getOptional(path) {
  const res = await call("GET", path)
  if (res.status === 404) return null
  return readJson("GET", path, res)
}

/** The item's files with their streams. */
export const getFiles = (itemId) =>
  call("GET", `/api/v1/items/${itemId}/files`).then((res) => readJson("GET", `/api/v1/items/${itemId}/files`, res))

/**
 * POST /api/v1/items/{id}/playback. A 422 (nothing on this device can play it) is answered,
 * not thrown: it carries the reasons.
 */
export async function startPlayback(itemId, request) {
  const path = `/api/v1/items/${itemId}/playback`
  const res = await call("POST", path, {...request, mediaTokens: false})
  if (res.status === 422) return res.json()
  return readJson("POST", path, res)
}

/** PUT the position. `keepalive` lets it outlive the page (closing the tab). */
export function reportProgress(itemId, positionMs, keepalive = false) {
  const path = `/api/v1/items/${itemId}/progress`
  return call("PUT", path, {positionMs: Math.max(0, Math.round(positionMs))}, keepalive)
    .then((res) => readJson("PUT", path, res))
    .catch((err) => console.warn(`[player] progress report at ${Math.round(positionMs)} ms failed:`, err))
}

/** Stops the session's ffmpeg and frees its segments. */
export function endSession(sessionId, keepalive = false) {
  const path = `/api/v1/sessions/${sessionId}`
  return call("DELETE", path, undefined, keepalive)
    .then((res) => res.ok || res.status === 404 || readJson("DELETE", path, res))
    .catch((err) => console.warn(`[player] ending session ${sessionId} failed:`, err))
}

/** Intro, credits and recap segments: [{type, startMs, endMs}]. */
export const getSegments = (fileId) => getOptional(`/api/v1/files/${fileId}/segments`).then((s) => s ?? [])

/** The trickplay manifest, or null until the server has made the thumbnails. */
export const getTrickplay = (fileId) => getOptional(`/api/v1/files/${fileId}/trickplay`)
