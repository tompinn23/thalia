#!/usr/bin/env bash
# Runs the Rust Thalia from the folder this zip unpacked to:
#
#   ./thalia.sh     start the server
#
# Settings are in thalia.env beside this script (or the file THALIA_CONFIG names). The first
# run writes one, with a generated secret. Data is kept in ./data. On first start with no
# accounts the server logs a one-time setup token: open /setup in a browser and use it.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
CONFIG=${THALIA_CONFIG:-$HERE/thalia.env}

if [[ ! -f $CONFIG ]]; then
    # 64 bytes or more, as the server requires.
    secret=$(head -c 64 /dev/urandom | base64 -w0)
    umask 077
    cat > "$CONFIG" <<EOF
# Thalia's settings, read by thalia.sh. Edit, then restart.

# The name sign-in issues tokens under: http://<this machine's name>:<PORT> when not set.
# Changing it signs every app out.
# THALIA_ISSUER=https://media.example.com

# Where Thalia listens: the port, and the address (:: is every interface; 127.0.0.1 or ::1
# is this machine only, for a proxy in front).
PORT=4000
LISTEN_ADDRESS=::

# A proxy in front: its address or CIDR range, to take each client's from X-Forwarded-For.
# THALIA_TRUSTED_PROXIES=127.0.0.1,::1

# The database, artwork, thumbnails, logs, and in native/ ffmpeg and its libraries.
DATA_DIR=$HERE/data

# Signs sign-in cookies and media tokens. Changing it signs everyone out.
SECRET_KEY_BASE=$secret
EOF
    echo "Wrote $CONFIG." >&2
fi

set -a
# shellcheck source=/dev/null
. "$CONFIG"
set +a

export THALIA_WEB_APP_DIR=${THALIA_WEB_APP_DIR:-$HERE/web}
exec "$HERE/thalia" serve
