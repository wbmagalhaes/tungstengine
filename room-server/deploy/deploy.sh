#!/usr/bin/env bash
set -euo pipefail

HOST="${HOST:?usage: make deploy-rooms HOST=<ssh host>}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BINARY="$ROOT/target/release/room-server"

cd "$ROOT"
cargo build --release -p tungstengine_room_server
strip -o "$BINARY.small" "$BINARY"

ssh "$HOST" 'mkdir -p ~/room-server/bin'
scp -q "$BINARY.small" "$HOST:room-server/bin/room-server.new"

ssh "$HOST" 'bash -s' <<'REMOTE'
set -euo pipefail
new=~/room-server/bin/room-server.new
if ldd "$new" | grep "not found"; then
    echo "the server is missing a library" >&2
    exit 1
fi
mv "$new" ~/room-server/bin/room-server
systemctl --user restart room-server
sleep 1
systemctl --user is-active room-server
REMOTE
