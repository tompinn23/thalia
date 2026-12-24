# Connecting to a server

How an app finds a thalia server, picks the best of its addresses, signs in, and keeps working as
it moves between networks. A server can be reached at several addresses: its LAN address, a VPN
address (Tailscale, WireGuard), a domain behind a proxy. The server doesn't know which one an app
can reach, so the app tries them all and uses the fastest that answers.

The endpoints named here are in [openapi.yaml](openapi.yaml).

## What to store per server

| Field          | From                                    | Notes                                         |
| -------------- | --------------------------------------- | --------------------------------------------- |
| `id`           | `GET /api/v1/system/info`               | Who the server is. Never changes.             |
| `issuer`       | `GET /api/v1/system/info` (`url`)       | The name tokens carry in `iss`. Not an address to connect to. |
| `endpoints`    | `GET /api/v1/system/info`               | Addresses to try, replaced after every probe. |
| `lastAddress`  | the probe                               | The address that last worked.                 |
| tokens         | `/oauth/token`                          | Valid at every address.                       |

Keep `id`, `issuer` and `endpoints` after signing out, so the server can be found again.

## Finding a server the first time

Either way, end up with an address, then ask it `GET /api/v1/system/info` and store what it
returns.

- **On the LAN:** browse for the mDNS / DNS-SD service `_calliope._tcp`. Its TXT records are `id`,
  `version`, `url` and `api` (`/api/v1`). Use the address and port the service resolves to.
- **Typed:** the user enters an address (`http://192.168.1.20:4000`, `https://media.example.com`).

## Picking an address (the probe)

1. Gather the candidates: the stored `endpoints`, any address mDNS finds now, and `lastAddress`.
   Remove duplicates.
2. Send `GET <candidate>/api/v1/system/info` to every candidate at once, each with a timeout of
   about 2 seconds. It needs no credentials. Send no `Authorization` header.
3. Ignore any answer whose `id` isn't the stored `id`. Another server, or something else
   entirely, can be at an address that used to be this server's. **Never send a token to an
   address before its `id` matches.**
4. Use the first matching answer: the fastest route. Store it as `lastAddress`, and replace the
   stored `endpoints` with the answer's `endpoints`.
5. When nothing answers, the server is unreachable. Show that, keep the tokens, and probe again
   later.

Probe again:

- when the network changes (`NWPathMonitor` on Apple platforms);
- when the app returns to the foreground;
- when a request fails to connect or times out. Don't probe when the server answers with an
  HTTP error: it was reached.

Keep using the current address while a probe runs, and switch when it ends.

## Using the address

Everything the server returns is a path relative to the server, never a full URL with a host:
file streams, HLS playlists and their segments, images, trickplay sheets, chapter pictures,
subtitles and fonts. Join each path onto the current address when making the request.

- Never store a full media URL. Store the path, or the item's id.
- A playback already running may stay on the address it started on. Requests after a switch use
  the new address.

## Tokens and signing in

Tokens are valid at every one of a server's addresses. Sign in once, through whichever address
the probe picks, and use the same tokens everywhere.

- **`iss` is a name, not an address.** Access and ID tokens carry `iss` = the stored `issuer`
  whichever address issued them. By default it is `http://<server hostname>:<port>`, which may not
  resolve from the device. Check `iss` against the stored `issuer`, never against the address in
  use.
- **Discovery** (`/.well-known/openid-configuration`): `issuer` is the same at every address. The
  endpoint URLs (`authorization_endpoint`, `token_endpoint`, `jwks_uri`...) are on the address it
  was fetched from. Fetch it from the current address. After switching address, fetch it again,
  or build the URLs as the current address plus `/oauth/authorize`, `/oauth/token`,
  `/oauth/device_authorization`, `/oauth/revoke`, `/oauth/userinfo` and `/oauth/jwks`.
- **Browser sign-in** (authorization code with PKCE): open `/oauth/authorize` on the current
  address. The `iss` in the redirect is the stored `issuer` (RFC 9207), not that address.
- **Device sign-in** (TVs): `POST /oauth/device_authorization` on the current address. Show
  `verification_uri` and `user_code` exactly as returned. The URI is on the address the device
  asked at, so a phone on the same network can open it.
- **Refreshing:** `POST /oauth/token` with the refresh token on the current address. If the
  request can't connect, probe, then retry on the new address. If the answer is lost, send
  the same refresh token again: it works until its replacement is used. Only an `invalid_grant` answer
  means signing in again.

## iOS and other Apple platforms: HTTP and HTTPS

The server speaks plain HTTP. TLS, where there is any, comes from a proxy in front of it
(`tailscale serve`, Caddy, nginx), with a certificate from a public authority.

- Set `NSAllowsLocalNetworking` in `NSAppTransportSecurity`. It allows plain HTTP to LAN IP
  addresses and `.local` names.
- Off the LAN, App Transport Security blocks plain HTTP, Tailscale's `100.x.y.z` addresses
  included: they are not a local range. Only `https://` addresses with a trusted certificate
  work there, such as `https://<host>.<tailnet>.ts.net` from `tailscale serve`.
- Leave the blocked candidates in the probe: they fail fast, and they may work on another
  network or platform.
- Don't accept self-signed certificates, and don't pin certificates. AVPlayer and
  `ASWebAuthenticationSession` can't use a pinned certificate.

## Summary

1. Store `id`, `issuer`, `endpoints` and `lastAddress` per server.
2. Probe `GET /api/v1/system/info` on every candidate at once; use the fastest whose `id` matches.
3. Probe again on network change, on foreground, and on connection failures.
4. Build every request from the current address plus the path the server gave.
5. Use one set of tokens everywhere; check `iss` against the stored issuer.
6. Off the LAN on iOS, only trusted `https://` addresses work.
