#!/bin/sh
# Try a real update on a Mac: from the last published MOHAN to the one just packaged.
#   sh scripts/test-mac-update.sh [DIST_DIR] [OLD_ZIP]        (after scripts/package-mac.sh)
#
#  1. find the newest published version that is older than this build, download its MOHAN-<version>-mac.zip
#     from the project's GitHub Releases and check it against that release's SHA256SUMS.txt
#     (or use OLD_ZIP, an older MOHAN-<version>-mac.zip you already have)
#  2. install it, start it so it makes its own database, and register a patient
#  3. close it
#  4. offer this build from a local copy of the update feed: the old app must download it, replace itself
#     and open again
#  5. the data must have come along: the patient is still there, the database has this build's newest
#     migration and the main pages answer
#
# scripts/test-mac-app.sh tries the updater with the same build on both sides. This one tries what an
# installed copy really goes through: the old program, and a database made by the old program.
#
# Uses its own data folder (MOHAN_DATA_DIR), so a real MOHAN on this Mac is not touched. Port 4310 must be free.
# If nothing older has been published (a first release) it says so and passes.
set -eu
DIST="$(cd "${1:-dist}" && pwd)"
OLD_ZIP="${2:-}"
[ -z "$OLD_ZIP" ] || OLD_ZIP="$(cd "$(dirname "$OLD_ZIP")" && pwd)/$(basename "$OLD_ZIP")"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")"
NEW_ZIP="$DIST/MOHAN-$VERSION-mac.zip"
REPO="${GITHUB_REPOSITORY:-drtejassheth/MOHAN}"
HEALTH="http://127.0.0.1:4310/v1/health"
WORK="$(mktemp -d)"
export MOHAN_DATA_DIR="$WORK/data"
APP="$WORK/Applications/MOHAN.app"
CHECK="$WORK/check.py"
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
  rm -rf "$WORK"
}
trap cleanup EXIT

# The parts that talk to GitHub and to MOHAN's server. It never prints a token.
cat > "$CHECK" <<'EOF'
import json, os, sys, urllib.error, urllib.request, uuid

SERVER = "http://127.0.0.1:4310"
PAGES = ["/v1/me", "/v1/catalog", "/v1/visits/active", "/v1/ed/board", "/v1/bills", "/v1/hr/me",
         "/v1/hospital", "/v1/registers", "/v1/pharmacy/prescriptions"]


def version(text):
    try:
        a, b, c = text.strip().lstrip("v").split(".")
        return int(a), int(b), int(c)
    except ValueError:
        return None


def previous(repo, new):
    """Newest published version older than `new` that has a Mac update file: prints 'version zip-url sums-url'."""
    req = urllib.request.Request(f"https://api.github.com/repos/{repo}/releases?per_page=100")
    req.add_header("accept", "application/vnd.github+json")
    req.add_header("user-agent", "mohan-update-check")
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if token:
        req.add_header("authorization", "Bearer " + token)
    with urllib.request.urlopen(req, timeout=60) as r:
        releases = json.loads(r.read())
    best = None
    for rel in releases:
        v = version(rel.get("tag_name") or "")
        if v is None or v >= version(new) or rel.get("draft") or rel.get("prerelease"):
            continue
        files = {a["name"]: a["browser_download_url"] for a in rel.get("assets", [])}
        name = "MOHAN-%d.%d.%d-mac.zip" % v
        if name in files and "SHA256SUMS.txt" in files and (best is None or v > best[0]):
            best = (v, files[name], files["SHA256SUMS.txt"])
    if best:
        print("%d.%d.%d" % best[0], best[1], best[2])


def call(method, path, token=None, body=None, once=False):
    req = urllib.request.Request(SERVER + path, method=method, data=json.dumps(body).encode() if body is not None else None)
    req.add_header("content-type", "application/json")
    if token:
        req.add_header("authorization", "Bearer " + token)
    if once:
        req.add_header("idempotency-key", str(uuid.uuid4()))
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read() or b"{}")
        except ValueError:
            return e.code, {}


def sign_in():
    # Test versions open without a password (docs/05). When sign-in comes back this needs a test account.
    status, body = call("POST", "/v1/auth/open", body={"username": "master.demo", "facilityCode": "FAC-01"})
    if status not in (200, 201):
        sys.exit(f"could not sign in (HTTP {status})")
    return body["token"]


def before():
    status, body = call("POST", "/v1/arrivals", sign_in(),
                        {"givenName": "Update", "familyName": "Check", "unit": "Med1a", "complaint": "update check"}, once=True)
    if status not in (200, 201):
        sys.exit(f"could not register a patient (HTTP {status}: {body})")
    print(body["patientId"])


def after(patient):
    token = sign_in()
    status, body = call("GET", f"/v1/patients/{patient}", token)
    if status != 200 or body.get("patient", {}).get("givenName") != "Update":
        sys.exit(f"the patient registered before the update is not there (HTTP {status})")
    print("patient kept:", body["patient"]["givenName"], body["patient"].get("familyName") or "", body["patient"].get("uhid") or "")
    for path in PAGES:
        status, body = call("GET", path, token)
        if status != 200:
            sys.exit(f"{path} answered HTTP {status}: {body}")
    print("pages answer:", " ".join(PAGES))
    # The medicine list is put into the database by the program; a database made by an older one must get it too.
    status, body = call("GET", "/v1/rx/compositions?q=paracetamol", token)
    if status != 200 or not body.get("compositions"):
        sys.exit(f"the medicine list is empty after the update (HTTP {status}: {body})")
    print("medicine list loaded:", len(body["compositions"]), "matches for paracetamol")
    status, body = call("GET", "/v1/health")
    if status != 200 or body.get("status") != "ok" or not body.get("database", {}).get("ok"):
        sys.exit(f"the server is not healthy after the update: {body}")
    print("server healthy")


if __name__ == "__main__":
    what = sys.argv[1]
    if what == "previous":
        previous(sys.argv[2], sys.argv[3])
    elif what == "older":
        a, b = version(sys.argv[2]), version(sys.argv[3])
        sys.exit(0 if a is not None and b is not None and a < b else 1)
    elif what == "before":
        before()
    elif what == "after":
        after(sys.argv[2])
EOF

curl -sf --max-time 2 "$HEALTH" >/dev/null && fail "something already answers on port 4310 — close MOHAN first"
[ -f "$NEW_ZIP" ] || fail "run scripts/package-mac.sh first ($NEW_ZIP not found)"

say "1. The last published version"
if [ -z "$OLD_ZIP" ]; then
  FOUND="$(python3 "$CHECK" previous "$REPO" "$VERSION")" || fail "could not read the published versions of $REPO"
  if [ -z "$FOUND" ]; then
    printf 'No published version older than %s: nothing to update from.\n\nNOTHING TO CHECK (MOHAN %s, macOS)\n' "$VERSION" "$VERSION"
    exit 0
  fi
  set -- $FOUND
  OLD_ZIP="$WORK/old/MOHAN-$1-mac.zip"
  mkdir -p "$WORK/old"
  curl -fsSL --retry 3 -o "$OLD_ZIP" "$2" || fail "could not download MOHAN $1"
  curl -fsSL --retry 3 -o "$WORK/old/SHA256SUMS.txt" "$3" || fail "could not download the checksums of MOHAN $1"
  WANT="$(awk -v f="MOHAN-$1-mac.zip" '{ n = $2; sub(/^\*/, "", n); if (n == f) print $1 }' "$WORK/old/SHA256SUMS.txt")"
  GOT="$(shasum -a 256 "$OLD_ZIP" | awk '{ print $1 }')"
  [ -n "$WANT" ] && [ "$WANT" = "$GOT" ] || fail "the downloaded MOHAN $1 does not match its published checksum"
  echo "downloaded MOHAN $1 from $REPO, checksum matches"
else
  [ -f "$OLD_ZIP" ] || fail "$OLD_ZIP not found"
  echo "using $OLD_ZIP"
fi

say "2. Install it, start it (the first start downloads PostgreSQL once), register a patient"
mkdir -p "$WORK/Applications"
ditto -x -k "$OLD_ZIP" "$WORK/Applications"
[ -x "$APP/Contents/MacOS/MOHAN" ] || fail "the older version did not unpack to MOHAN.app"
GOT="$("$APP/Contents/MacOS/MOHAN" --version)"
OLD_VERSION="${GOT#MOHAN }"
python3 "$CHECK" older "$OLD_VERSION" "$VERSION" || fail "'$GOT' is not older than this build ($VERSION)"
echo "$GOT"
"$APP/Contents/MacOS/MOHAN" >/dev/null 2>&1 &
wait_health 420 || fail "the $OLD_VERSION server did not answer"
PATIENT="$(python3 "$CHECK" before)" || fail "could not register a patient in $OLD_VERSION"
echo "patient registered"

say "3. Close it"
for p in $(app_pids); do kill "$p"; done
wait_stopped 60 || fail "the $OLD_VERSION server kept running after the app closed"
echo "stopped"

say "4. Update: offer version $VERSION from a local feed"
mkdir -p "$WORK/feed"
cp "$NEW_ZIP" "$WORK/feed/"
python3 "$ROOT/packaging/make-feed.py" "$VERSION" "$WORK/feed" "$ROOT/packaging/whats-new.md" > "$WORK/feed/latest.json"
(cd "$WORK/feed" && exec python3 -m http.server 8799 --bind 127.0.0.1 >"$WORK/feed.log" 2>&1) &
FEED_PID=$!
export MOHAN_UPDATE_URL="http://127.0.0.1:8799"
# On GitHub's Mac this feed has taken over half a minute to answer, so it gets two minutes.
wait_feed 120 || fail "the local update feed did not start"
"$APP/Contents/MacOS/MOHAN" --update || fail "--update reported a problem"
wait_health 240 || fail "the updated app did not start"
GOT="$("$APP/Contents/MacOS/MOHAN" --version)"
[ "$GOT" = "MOHAN $VERSION" ] || fail "after the update --version said '$GOT', expected 'MOHAN $VERSION'"
[ ! -e "$APP.previous" ] || fail "the old copy was left behind"
codesign --verify --deep --strict "$APP" || fail "the replaced app's signature is not valid"
echo "$GOT is running on the data made by $OLD_VERSION"

say "5. The data came along"
python3 "$CHECK" after "$PATIENT" || fail "the data is not right after the update"
LAST="$(ls "$ROOT/crates/mohan-api/migrations" | sort | tail -1)"
grep -q "applied $LAST" "$MOHAN_DATA_DIR/logs/server.log" || fail "the database did not get $LAST"
echo "database has $LAST"

for p in $(app_pids); do kill "$p"; done
wait_stopped 60 || fail "the server kept running after the app closed"

printf '\nALL CHECKS PASSED (MOHAN %s -> %s, macOS)\n' "$OLD_VERSION" "$VERSION"
