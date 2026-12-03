#!/usr/bin/env bash
# Runs Thalia from the folder this zip unpacked to:
#
#   ./thalia.sh                     start the server
#   ./thalia.sh create-admin NAME   make NAME an admin (asks for a password if it's a new account)
#
# Settings are in thalia.env beside this script (or the file THALIA_CONFIG names). The first
# run writes one, with a generated secret, data kept in ./data, and the address clients reach
# the server at guessed from this machine's name: check THALIA_ISSUER in it, then restart.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
CONFIG=${THALIA_CONFIG:-$HERE/thalia.env}

if [[ ! -f $CONFIG ]]; then
    # 64 bytes or more, as Phoenix requires.
    secret=$(head -c 64 /dev/urandom | base64 -w0)
    umask 077
    cat > "$CONFIG" <<EOF
# Thalia's settings, read by thalia.sh. Edit, then restart.

# The address clients (browsers, apps) reach the server at: what sign-in issues tokens for.
# http:// on your network, or https:// when a TLS proxy is in front.
THALIA_ISSUER=http://$(hostname -f 2>/dev/null || hostname):4000

# Where Thalia listens: the port, and the address (:: is every interface; 127.0.0.1 or ::1
# is this machine only, for a proxy in front that clients reach at THALIA_ISSUER).
PORT=4000
LISTEN_ADDRESS=::

# The database, and where artwork, thumbnails, subtitles and transcodes go.
DATABASE_PATH=$HERE/data/thalia.db
DATA_DIR=$HERE/data

# Signs sign-in cookies and media tokens. Changing it signs everyone out.
SECRET_KEY_BASE=$secret
EOF
    echo "Wrote $CONFIG: check THALIA_ISSUER in it is the address you'll use." >&2
fi

set -a
# shellcheck source=/dev/null
. "$CONFIG"
set +a

export PHX_SERVER=true
export FFMPEG_PATH=$HERE/ffmpeg/ffmpeg

mkdir -p "$DATA_DIR" "$(dirname "$DATABASE_PATH")"

case ${1:-start} in
    start)
        exec "$HERE/release/bin/thalia" start
        ;;
    create-admin)
        name=${2:?usage: thalia.sh create-admin NAME}
        read -rsp "Password for $name (10 or more characters; ignored if $name exists): " password; echo
        read -rsp "Again: " again; echo
        [[ $password == "$again" ]] || { echo "The passwords don't match." >&2; exit 1; }
        # Passed in the environment, so nothing in them is read as Elixir.
        THALIA_NEW_ADMIN=$name THALIA_NEW_PASSWORD=$password exec "$HERE/release/bin/thalia" eval \
            'Thalia.Release.create_admin(System.fetch_env!("THALIA_NEW_ADMIN"), System.fetch_env!("THALIA_NEW_PASSWORD"))'
        ;;
    *)
        echo "usage: thalia.sh [start | create-admin NAME]" >&2
        exit 1
        ;;
esac
