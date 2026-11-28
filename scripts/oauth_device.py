#!/usr/bin/env python3
"""Drive thalia's OAuth device flow (RFC 8628), like the TV app.

Standard library only. Steps:

  1. discovery       GET  /.well-known/openid-configuration
  2. start           POST /oauth/device_authorization
  3. approve         you type the code at /connect (or open the printed link)
  4. poll            POST /oauth/token  grant_type=device_code, every interval,
                     until tokens (handling authorization_pending, slow_down,
                     access_denied and expired_token)
  5. used up         polling again must be refused: tokens are given once
  6. userinfo        GET  /oauth/userinfo with the access token
  7. refresh         POST /oauth/token  grant_type=refresh_token (if given one)

The default client is the built-in TV app (calliope-tv), which seeds.exs
creates. Any client with the device_code grant works.

Usage:

  python scripts/oauth_device.py
  python scripts/oauth_device.py --client-id <uuid> --server http://localhost:4000
  python scripts/oauth_device.py --too-fast     # also check slow_down
  python scripts/oauth_device.py --open         # open the approval page in the browser
"""

import argparse
import base64
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import webbrowser

DEVICE_GRANT = "urn:ietf:params:oauth:grant-type:device_code"
TV_CLIENT = "8d4c2b1a-7e6f-4a3b-8c2d-5e9f0a1b2c22"


def jwt_payload(token: str) -> dict:
    """The claims of a JWT, NOT verified (only for looking at)."""
    payload = token.split(".")[1]
    return json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))


def request(method, url, form=None, token=None):
    """Returns (status, parsed JSON or text)."""
    data = urllib.parse.urlencode(form).encode() if form is not None else None
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Accept", "application/json")
    if data is not None:
        req.add_header("Content-Type", "application/x-www-form-urlencoded")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req) as resp:
            status, body = resp.status, resp.read()
    except urllib.error.HTTPError as e:
        status, body = e.code, e.read()
    try:
        return status, json.loads(body) if body else None
    except ValueError:
        return status, body.decode(errors="replace")


def step(n, title):
    print(f"\n== {n}. {title}")


def check(ok, message):
    print(("  ok   " if ok else "  FAIL ") + message)
    if not ok:
        sys.exit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--client-id", default=TV_CLIENT)
    parser.add_argument("--server", default="http://localhost:4000")
    parser.add_argument("--scope", default="openid profile library:read playback")
    parser.add_argument("--too-fast", action="store_true", help="poll twice at once first, to check slow_down")
    parser.add_argument("--open", action="store_true", help="open verification_uri_complete in the browser")
    args = parser.parse_args()

    step(1, "discovery")
    status, meta = request("GET", args.server.rstrip("/") + "/.well-known/openid-configuration")
    check(status == 200, "metadata")
    check(DEVICE_GRANT in meta.get("grant_types_supported", []), "device_code grant supported")

    step(2, "start")
    status, device = request("POST", meta["device_authorization_endpoint"], {
        "client_id": args.client_id,
        "scope": args.scope,
    })
    check(status == 200, f"status {status}: {device if status != 200 else 'codes'}")
    interval = device["interval"]
    deadline = time.monotonic() + device["expires_in"]

    def poll():
        return request("POST", meta["token_endpoint"], {
            "grant_type": DEVICE_GRANT,
            "client_id": args.client_id,
            "device_code": device["device_code"],
        })

    # Before the code is shown, so it can't have been approved yet: the
    # first poll is pending, and the second, straight after, too fast.
    if args.too_fast:
        step("2b", "slow_down")
        status, body = poll()
        check(body.get("error") == "authorization_pending", f"first poll is pending ({body})")
        status, body = poll()
        check(body.get("error") == "slow_down", f"polling again at once is told to slow down ({body})")
        interval += 5
        print(f"  interval is now {interval}s")

    step(3, "approve")
    print(f"\n      Go to   {device['verification_uri']}")
    print(f"      Enter   {device['user_code']}\n")
    print(f"  or open {device['verification_uri_complete']}")
    print(f"  (expires in {device['expires_in']}s; polling every {interval}s)")
    if args.open:
        webbrowser.open(device["verification_uri_complete"])

    step(4, "poll")
    while True:
        if time.monotonic() > deadline + interval:
            check(False, "the code expired without the server saying expired_token")
        time.sleep(interval)
        status, body = poll()
        error = body.get("error") if isinstance(body, dict) else None

        if status == 200:
            tokens = body
            check(True, "approved: got tokens")
            break
        elif error == "authorization_pending":
            print("  ...  waiting for approval")
        elif error == "slow_down":
            # RFC 8628 3.5: add 5 seconds to the interval from now on.
            interval += 5
            print(f"  ...  slow_down: interval is now {interval}s")
        elif error == "access_denied":
            check(False, "denied at /connect")
        elif error == "expired_token":
            check(False, "the code expired before it was approved")
        else:
            check(False, f"status {status}: {body}")

    print(f"  scope: {tokens['scope']}, expires_in: {tokens['expires_in']}")
    print(f"  access token claims: {json.dumps(jwt_payload(tokens['access_token']))}")
    if "id_token" in tokens:
        claims = jwt_payload(tokens["id_token"])
        print(f"  id_token claims: {json.dumps(claims)}")
        check(claims.get("aud") == args.client_id or args.client_id == "calliope-tv",
              "id_token aud is this client")

    step(5, "used up")
    time.sleep(interval)
    status, body = poll()
    check(status == 400, f"polling again after the tokens is refused ({body})")

    step(6, "userinfo")
    status, info = request("GET", meta["userinfo_endpoint"], token=tokens["access_token"])
    check(status == 200, f"status {status}: {info}")

    if "refresh_token" not in tokens:
        print("\nNo refresh token (the client lacks the refresh_token grant); stopping here.")
        return

    step(7, "token: refresh_token")
    status, refreshed = request("POST", meta["token_endpoint"], {
        "grant_type": "refresh_token",
        "client_id": args.client_id,
        "refresh_token": tokens["refresh_token"],
    })
    check(status == 200, f"status {status}: {refreshed if status != 200 else 'tokens'}")
    check(refreshed["refresh_token"] != tokens["refresh_token"], "a new refresh token (rotation)")

    print("\nAll good.")


if __name__ == "__main__":
    main()
