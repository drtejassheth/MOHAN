#!/bin/sh
# Try a packaged MOHAN on a Mac the way a person would use it, then try the updater end to end.
#   sh scripts/test-mac-app.sh [DIST_DIR]        (after scripts/package-mac.sh)
#
#  1. open the disk image and copy MOHAN.app out of it
#  2. start the app and wait until its own server answers
#  3. end the app abruptly and check the server and its database stop by themselves
#  4. offer the app a "newer version" from a local copy of the update feed and check that it downloads it,
#     verifies it, replaces itself and opens again
#
# Uses its own data folder (MOHAN_DATA_DIR), so a real MOHAN on this Mac is not touched. Port 4310 must be free.
set -eu
DIST="$(cd "${1:-dist}" && pwd)"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")"
DMG="$DIST/MOHAN-$VERSION-mac.dmg"
ZIP="$DIST/MOHAN-$VERSION-mac.zip"
HEALTH="http://127.0.0.1:4310/v1/health"
WORK="$(mktemp -d)"
export MOHAN_DATA_DIR="$WORK/data"
APP="$WORK/Applications/MOHAN.app"
FEED_PID=""

say() { printf '\n== %s\n' "$1"; }
fail() {
  printf '\nFAILED: %s\n' "$1" >&2
  [ -f "$MOHAN_DATA_DIR/logs/server.log" ] && { echo "--- server log"; tail -30 "$MOHAN_DATA_DIR/logs/server.log"; }
  [ -f "$WORK/feed.log" ] && { echo "--- update feed log"; tail -20 "$WORK/feed.log"; }
  exit 1
}
app_pids() { pgrep -f "$APP/Contents/MacOS/MOHAN" || true; }
server_running() { pgrep -f "$APP/Contents/MacOS/mohan-server" >/dev/null || pgrep -f "$MOHAN_DATA_DIR/postgres" >/dev/null; }
wait_health() { i=0; until curl -sf --max-time 3 "$HEALTH" >/dev/null; do i=$((i+1)); [ "$i" -lt "$1" ] || return 1; sleep 1; done; }
# The local update feed answers (a fixed pause is not enough on a busy machine).
wait_feed() { i=0; until curl -sf --max-time 3 "$MOHAN_UPDATE_URL/latest.json" >/dev/null; do i=$((i+1)); [ "$i" -lt "$1" ] || return 1; sleep 1; done; }
wait_stopped() { i=0; while server_running || curl -sf --max-time 1 "$HEALTH" >/dev/null; do i=$((i+1)); [ "$i" -lt "$1" ] || return 1; sleep 1; done; }
cleanup() {
  for p in $(app_pids); do kill "$p" 2>/dev/null || true; done
  [ -n "$FEED_PID" ] && kill "$FEED_PID" 2>/dev/null || true
  wait_stopped 60 || true
  hdiutil detach "$WORK/mnt" -quiet 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

curl -sf --max-time 2 "$HEALTH" >/dev/null && fail "something already answers on port 4310 — close MOHAN first"
[ -f "$DMG" ] && [ -f "$ZIP" ] || fail "run scripts/package-mac.sh first ($DMG not found)"

say "1. Install from the disk image"
mkdir -p "$WORK/mnt" "$WORK/Applications"
hdiutil attach -nobrowse -readonly -mountpoint "$WORK/mnt" "$DMG" >/dev/null
[ -L "$WORK/mnt/Applications" ] || fail "the disk image has no Applications shortcut"
ditto "$WORK/mnt/MOHAN.app" "$APP"
hdiutil detach "$WORK/mnt" -quiet
codesign --verify --deep --strict "$APP" || fail "the app's signature is not valid"
echo "built for: $(lipo -archs "$APP/Contents/MacOS/MOHAN") · server: $(lipo -archs "$APP/Contents/MacOS/mohan-server")"
for a in $(lipo -archs "$APP/Contents/MacOS/MOHAN"); do      # the other half of a universal build, through Rosetta
  [ "$a" = "$(uname -m)" ] && continue
  if OTHER="$(arch "-$a" "$APP/Contents/MacOS/MOHAN" --version 2>/dev/null)"; then echo "$a build runs: $OTHER"
  else echo "note: the $a build could not be run on this Mac"; fi
done
GOT="$("$APP/Contents/MacOS/MOHAN" --version)"
[ "$GOT" = "MOHAN $VERSION" ] || fail "--version said '$GOT', expected 'MOHAN $VERSION'"
echo "$GOT"

say "2. Start the app; its server should answer (the first start downloads PostgreSQL once)"
"$APP/Contents/MacOS/MOHAN" >/dev/null 2>&1 &
wait_health 420 || fail "the server did not answer"
curl -s "$HEALTH"; echo
curl -s "$HEALTH" | grep -q '"embedded"' || fail "the server is not using its own database"
[ -d "$MOHAN_DATA_DIR/postgres" ] || fail "the database is not in the app's data folder"

say "3. End the app abruptly; the server and database should stop by themselves"
for p in $(app_pids); do kill -9 "$p"; done
wait_stopped 60 || fail "the server kept running after the app closed"
echo "stopped"

say "4. Update: offer version 99.0.0 from a local feed"
mkdir -p "$WORK/feed"
cp "$ZIP" "$WORK/feed/MOHAN-99.0.0-mac.zip"
python3 "$ROOT/packaging/make-feed.py" 99.0.0 "$WORK/feed" > "$WORK/feed/latest.json"
(cd "$WORK/feed" && exec python3 -m http.server 8799 --bind 127.0.0.1 >"$WORK/feed.log" 2>&1) &
FEED_PID=$!
export MOHAN_UPDATE_URL="http://127.0.0.1:8799"
wait_feed 30 || fail "the local update feed did not start"
touch "$APP/Contents/old-copy"                       # disappears when the app is replaced
"$APP/Contents/MacOS/MOHAN" --update || fail "--update reported a problem"
wait_health 180 || fail "the updated app did not start"
[ ! -e "$APP/Contents/old-copy" ] || fail "the app was not replaced"
[ ! -e "$APP.previous" ] || fail "the old copy was left behind"
codesign --verify --deep --strict "$APP" || fail "the replaced app's signature is not valid"
grep -q '"attempts":1' "$MOHAN_DATA_DIR/updates/ready.json" || fail "the update was not recorded"
echo "replaced and running again"

say "5. A damaged download must be refused"
for p in $(app_pids); do kill "$p"; done
wait_stopped 60 || fail "the server kept running after the app closed"
printf 'x' >> "$WORK/feed/MOHAN-99.0.0-mac.zip"      # no longer matches the feed's checksum
touch "$APP/Contents/old-copy"
if "$APP/Contents/MacOS/MOHAN" --update 2>"$WORK/err.txt"; then fail "a damaged download was accepted"; fi
grep -q "checksum" "$WORK/err.txt" || fail "unexpected error: $(cat "$WORK/err.txt")"
[ -e "$APP/Contents/old-copy" ] || fail "the app was replaced by a damaged download"
echo "refused: $(cat "$WORK/err.txt")"

printf '\nALL CHECKS PASSED (MOHAN %s, macOS)\n' "$VERSION"
