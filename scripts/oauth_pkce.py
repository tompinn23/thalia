#!/usr/bin/env python3
"""Drive thalia's OAuth authorization code flow with PKCE, like a native app.

Standard library only. Steps:

  1. discovery       GET  /.well-known/openid-configuration
  2. authorize       opens the browser at /oauth/authorize (sign in there)
  3. callback        catches the redirect on http://127.0.0.1:PORT/callback
  4. token           POST /oauth/token  grant_type=authorization_code
  5. userinfo        GET  /oauth/userinfo with the access token
  6. refresh         POST /oauth/token  grant_type=refresh_token (rotation)
  7. revoke          POST /oauth/revoke, then that refresh token is refused
  8. code reuse      the same code a second time must be refused

The client must be registered with the redirect URI
http://127.0.0.1/callback (a loopback URI: any port is accepted, RFC 8252
section 7.3) and the authorization_code (and, for steps 6-8, refresh_token)
grants. To make one in dev:

  mix run -e 'IO.puts(Thalia.Repo.insert!(%Thalia.Apps.Client{name: "PKCE test", redirect_uris: ["http://127.0.0.1/callback"], grant_types: ["authorization_code", "refresh_token"], scopes: ~w(openid profile library:read playback)}).client_id)'

--port 0 (the default) lets the OS pick a free port, as a real app would.

Usage:

  python scripts/oauth_pkce.py --client-id <uuid>
  python scripts/oauth_pkce.py --client-id <uuid> --server http://localhost:4000 --port 8765
"""

import argparse
import base64
import hashlib
import http.server
import json
import secrets
import sys
import urllib.error
import urllib.parse
import urllib.request
import webbrowser


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def jwt_payload(token: str) -> dict:
    """The claims of a JWT, NOT verified (only for looking at)."""
    payload = token.split(".")[1]
    return json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))


def request(method, url, form=None, token=None):
    """Returns (status, headers, parsed JSON or text)."""
    data = urllib.parse.urlencode(form).encode() if form is not None else None
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Accept", "application/json")
    if data is not None:
        req.add_header("Content-Type", "application/x-www-form-urlencoded")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req) as resp:
            status, headers, body = resp.status, resp.headers, resp.read()
    except urllib.error.HTTPError as e:
        status, headers, body = e.code, e.headers, e.read()
    try:
        return status, headers, json.loads(body) if body else None
    except ValueError:
        return status, headers, body.decode(errors="replace")


def refresh(meta, client_id, refresh_token):
    return request("POST", meta["token_endpoint"], {
        "grant_type": "refresh_token",
        "client_id": client_id,
        "refresh_token": refresh_token,
    })


def step(n, title):
    print(f"\n== {n}. {title}")


def check(ok, message):
    print(("  ok   " if ok else "  FAIL ") + message)
    if not ok:
        sys.exit(1)


class CallbackHandler(http.server.BaseHTTPRequestHandler):
    """Catches /callback and keeps its query on the server."""

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path != "/callback":
            self.send_response(404)
            self.end_headers()
            return
        self.server.callback = dict(urllib.parse.parse_qsl(url.query))
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(b"<p>Done. You can close this tab and go back to the terminal.</p>")

    def log_message(self, *args):
        pass


def wait_for_callback(server) -> dict:
    """Serves requests until /callback arrives, and returns its query."""
    server.callback = None
    with server:
        while server.callback is None:
            server.handle_request()
    return server.callback


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--client-id", required=True)
    parser.add_argument("--server", default="http://localhost:4000")
    parser.add_argument("--port", type=int, default=0, help="0: any free port")
    parser.add_argument("--scope", default="openid profile library:read playback")
    parser.add_argument("--prompt", choices=["none", "login"], help="passed to /oauth/authorize")
    args = parser.parse_args()

    # Bind first, so the redirect URI can name the port the OS picked.
    server = http.server.HTTPServer(("127.0.0.1", args.port), CallbackHandler)
    redirect_uri = f"http://127.0.0.1:{server.server_port}/callback"

    step(1, "discovery")
    status, _, meta = request("GET", args.server.rstrip("/") + "/.well-known/openid-configuration")
    check(status == 200, f"metadata (issuer {meta.get('issuer') if isinstance(meta, dict) else '?'})")
    check("S256" in meta.get("code_challenge_methods_supported", []), "S256 supported")

    step(2, "authorize")
    # PKCE (RFC 7636): a random verifier stays here; only its hash is sent now.
    verifier = b64url(secrets.token_bytes(32))
    challenge = b64url(hashlib.sha256(verifier.encode()).digest())
    state = b64url(secrets.token_bytes(16))
    nonce = b64url(secrets.token_bytes(16))

    params = {
        "response_type": "code",
        "client_id": args.client_id,
        "redirect_uri": redirect_uri,
        "scope": args.scope,
        "state": state,
        "nonce": nonce,
        "code_challenge": challenge,
        "code_challenge_method": "S256",
    }
    if args.prompt:
        params["prompt"] = args.prompt
    url = meta["authorization_endpoint"] + "?" + urllib.parse.urlencode(params)
    print(f"  opening {url}")
    print("  sign in in the browser (and Allow, for an app an admin registered);")
    print("  waiting for the redirect ...")
    webbrowser.open(url)

    step(3, "callback")
    callback = wait_for_callback(server)
    print(f"  got {sorted(callback)}")
    check(callback.get("state") == state, "state matches (no CSRF)")
    check(callback.get("iss") == meta["issuer"], "iss is the issuer (RFC 9207)")
    if "error" in callback:
        check(False, f"error {callback['error']}: {callback.get('error_description')}")
    code = callback["code"]

    step(4, "token: authorization_code")
    status, headers, tokens = request("POST", meta["token_endpoint"], {
        "grant_type": "authorization_code",
        "client_id": args.client_id,
        "code": code,
        "redirect_uri": redirect_uri,
        "code_verifier": verifier,
    })
    check(status == 200, f"status {status}: {tokens if status != 200 else 'tokens'}")
    check(headers.get("Cache-Control") == "no-store", "Cache-Control: no-store")
    print(f"  scope: {tokens['scope']}, expires_in: {tokens['expires_in']}")
    print(f"  access token claims: {json.dumps(jwt_payload(tokens['access_token']))}")
    if "id_token" in tokens:
        claims = jwt_payload(tokens["id_token"])
        print(f"  id_token claims: {json.dumps(claims)}")
        check(claims.get("nonce") == nonce, "id_token nonce matches")
        check(claims.get("aud") == args.client_id, "id_token aud is this client")

    step(5, "userinfo")
    status, _, info = request("GET", meta["userinfo_endpoint"], token=tokens["access_token"])
    check(status == 200, f"status {status}: {info}")

    if "refresh_token" not in tokens:
        print("\nNo refresh token (the client lacks the refresh_token grant); stopping here.")
        return

    step(6, "token: refresh_token")
    old = tokens["refresh_token"]
    status, _, refreshed = refresh(meta, args.client_id, old)
    check(status == 200, f"status {status}: {refreshed if status != 200 else 'tokens'}")
    check(refreshed["refresh_token"] != old, "a new refresh token (rotation)")

    step(7, "revoke")
    status, _, body = request("POST", meta["revocation_endpoint"], {
        "token": refreshed["refresh_token"],
        "token_type_hint": "refresh_token",
        "client_id": args.client_id,
    })
    check(status == 200, f"revoke answers 200 ({body})")
    status, _, body = refresh(meta, args.client_id, refreshed["refresh_token"])
    check(status == 400, f"the revoked refresh token is refused ({body})")

    # Last, because it isn't harmless: a reused code is treated as stolen,
    # and thalia revokes every token the code gave out (RFC 6749 4.1.2).
    # Reusing an old refresh token does the same to its family; the test
    # suite checks that (test/thalia_web/controllers/oauth).
    step(8, "code reuse")
    status, _, body = request("POST", meta["token_endpoint"], {
        "grant_type": "authorization_code",
        "client_id": args.client_id,
        "code": code,
        "redirect_uri": redirect_uri,
        "code_verifier": verifier,
    })
    check(status == 400, f"the same code a second time is refused ({body})")

    print("\nAll good.")


if __name__ == "__main__":
    main()
