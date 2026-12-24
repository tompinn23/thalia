# API and auth specification

State as of 2026-12-12. The HTTP surface and who may use it. Request and response shapes are in
[openapi.yaml](openapi.yaml). How client apps find a server and
sign in is in [connecting.md](connecting.md).

## Wire conventions

- JSON with camelCase keys; ids are strings; timestamps are ISO 8601 in UTC.
- Errors are `{"status": 400, "title": "...", "details": {}}`. Invalid input is 400
  "Invalid request" with `details: {field: [messages]}`; a body of the wrong shape or type puts
  the parser's message in `details.body`. Message wording is not part of the contract.
- A path id that is not a positive integer is 404.
- Paging is `limit` (1 to 500, default 100) and `offset` (default 0).
- Media URLs in responses are paths relative to the server, never full URLs.

## Routes under `/api`

No credentials, never cached:

| Route | |
|---|---|
| `GET /api/health` | liveness |
| `GET /api/v1/system/info` | server id, issuer and endpoints |
| `GET, POST /api/v1/setup` | create the first admin |

Signed in, under `/api/v1`:

| Area | Routes |
|---|---|
| Libraries | `GET /libraries`, `/libraries/{id}`, `/{id}/filters`, `/{id}/recent`, `/{id}/items` |
| Library management | `POST /libraries`; `PATCH, DELETE /libraries/{id}`; `POST /{id}/refresh`; `GET /health`, `/health/{id}/{category}`; `PUT /{id}/naming`, `/{id}/settings`; `POST /{id}/roots`, `/{id}/trickplay`; `DELETE /{id}/roots/{rootId}` |
| Scans | `GET, POST /libraries/{id}/scans`; `GET /scans/{id}`, `/scans/events` (server-sent events) |
| Items | `GET /items/{id}`, `/children`, `/episodes`, `/files`; `GET /search/{query}` |
| Artwork | `GET /items/{id}/images/{kind}`, `/items/{id}/people/{index}/image` (`maxWidth`, `maxHeight`) |
| Watch state | `PUT /items/{id}/progress`; `PUT, DELETE /items/{id}/played`, `/items/{id}/watchlist` |
| Playback | `POST /items/{id}/playback`; `GET, HEAD /files/{id}/stream` |
| HLS sessions | `GET /sessions/{id}/{name}`; `DELETE /sessions/{id}` |
| File extras | `GET /files/{id}/subtitles/{name}`, `/fonts/{streamIndex}`, `/trickplay[/{name}]`, `/chapters[/{name}]`, `/segments` |
| Lists | `/collections` and `/playlists`: list, create, read, update, delete, and their items |
| Own account | `GET /me`, `/me/home`, `/me/continue`, `/me/history`, `/me/watchlist`, `/me/devices`; `GET, PUT /me/preferences`; `DELETE /me/devices/{id}`; `GET, PUT /me/email`; `POST /me/password`, `/me/sign-out` |
| Metadata sources | `GET /metadata`; `POST /metadata/providers`; `PATCH, DELETE /metadata/providers/{id}`; `PUT /metadata/providers/order`; `PUT, PATCH, DELETE /metadata/fanart`; `POST .../test` for either |
| Tasks | `GET /tasks`; `DELETE /trickplay/queue` |
| Admin | `/users`, `/clients`, `/settings`, `GET /audit`, `/keys`, `POST /keys/rotate`, `GET /now-playing`, `/hardware`, `/logs`, `/system/addresses` |

Provider API keys can be set but not read back. Outside `/api/v1`, `POST /api/hooks/arr` is
Sonarr's and Radarr's webhook, with its own password.

## Who may call

`/api/v1` accepts, in this order of precedence:

1. `Authorization: Bearer <access token>`. A bad token is refused; there is no fallback to the
   cookie.
2. A media token, `?t=`, on media routes only.
3. The browser session cookie. Such a request is refused if the browser marks it cross-site,
   and anything but `GET`, `HEAD` and `OPTIONS` needs `X-CSRF: 1`.

The user must exist and not be disabled.

| Scope | Allows | Users | Admins |
|---|---|---|---|
| `openid`, `profile` | identity | yes | yes |
| `library:read` | browsing, artwork, scans (read) | yes | yes |
| `playback` | playing, watch state, segments | yes | yes |
| `library:manage` | libraries, scans, collections, tasks | no | yes |
| `admin` | users, apps, settings, keys, audit | no | yes |

A cookie session has whatever the user's role allows; a token has only what it was granted.
Listing and revoking your own devices, changing your password and signing out everywhere are for
the cookie session and the built-in apps only, whatever another app's token was granted.
Playlists need no scope and are visible to their owner only. An HLS session belongs to its owner
(and admins); to anyone else it is 404. Per-library access control is not built.

## OAuth and OpenID Connect

Public clients only: no client secrets.

| Endpoint | |
|---|---|
| `/.well-known/openid-configuration`, `/.well-known/oauth-authorization-server` | discovery |
| `/oauth/jwks` | signing keys, cached 5 minutes |
| `/oauth/authorize` | authorization code with PKCE |
| `/oauth/device_authorization`, `/oauth/device`, `/connect` | device flow (RFC 8628) |
| `/oauth/token`, `/oauth/revoke`, `/oauth/userinfo` | |

| Credential | Lifetime | Notes |
|---|---|---|
| Authorization code | 60 s | |
| Device code | 10 min | polled every 5 s; 8 characters typed by the user |
| Access token | 1 h | RS256 JWT, `typ: at+jwt` |
| Refresh token | 90 days | replaced on every use; works again, cancelling the replacement, until that has been used; any other reuse revokes that device's whole sign-in |
| Browser session | 14 days | reissued after 7 |
| Media token | 24 h, artwork 48 h | |

A "device" is one app's family of refresh tokens. The iOS and TV apps are built-in clients with
fixed UUIDs, also accepted as `calliope-ios` and `calliope-tv`.

Signing keys live in `signing_keys`. A rotated key is published before it signs, and the old one
verifies until its tokens expire. An immediate rotation stops old tokens at once.

### Media tokens

`v1.<kid>.<grant>.<iat>.<uid>.<mac>`, HMAC-SHA256 with a key derived from `SECRET_KEY_BASE`. For
players that cannot send a header. The resource comes from the path, not the token, so it works
only where it was issued: an HLS session, a file, its subtitles, trickplay or chapter pictures,
or artwork. It never calls the rest of the API.

## Accounts

Usernames are 3 to 30 of `a-z 0-9 _`, saved lower case; passwords are 10 to 72 characters,
hashed as `$pbkdf2-sha512$`. The server always keeps one working admin.

- **First run:** with no accounts, the server logs a one-time setup token, used at `/setup` or
  `POST /api/v1/setup`. It is held in memory, so a restart prints a new one. 10 wrong tokens in
  15 minutes block setup until the oldest ages out.
- **Guessing:** 10 wrong passwords for a username from one address within 15 minutes refuse
  more until the oldest ages out, at the log-in form and when changing a password. Behind a
  proxy that isn't trusted (below) every address is the proxy's, so guesses at a username also
  lock out its owner.
- **Client address:** the peer's, unless the peer is in `THALIA_TRUSTED_PROXIES`: then the last
  `X-Forwarded-For` entry that isn't a trusted proxy too. A trusted proxy's entry that is no IP
  address is a 400. No other forwarding header is read.
- **Sign-up:** `/users/register` is open to anyone who can reach the server and makes a `user`
  account, which can browse and play. It is refused until the first admin exists.

## Audit log

Sign-ins and failures, account, device and app changes, key rotations, settings changes, reused
refresh tokens and replayed codes, with the client's address. Kept 90 days.

## Web UI

Browser pages use the session cookie.

- **Plain forms** (askama, CSRF token in `_csrf_token`): `/users/log-in`, `/users/log-out`,
  `/users/register`, `/connect`, `/setup`, OAuth consent.
- **Web app** (Leptos, `webapp/`): `/`, `/search`, `/libraries/{id}`, `/movies/{id}`,
  `/shows/{id}`, `/play/{id}`, `/watch/{id}`, `/collections[/{id}]`, `/playlists[/{id}]`,
  `/account` and under it `email-and-password`, `playback`, `devices` and `this-device`, and
  `/admin` (libraries) and under it `metadata`, `tasks`, `health`, `server`, `playback`, `users`,
  `apps`, `security` and `logs`. It runs in the browser over `/api/v1`, signed in by the session
  cookie, and doesn't ask for a recently typed password on the admin pages. Its document, the
  same for every page, sends the signed-out to `/users/log-in` and back, and carries the
  session's CSRF token for the sign-out form. Its files, under `/app`, are public.

The player is JavaScript in `assets/js/player`, driven by the JSON API. Artwork for the pages is
served from `/media/...` by cookie.

## Not built

Downloads (offline copies) and per-item metadata editing.
