#!/bin/zsh
# Double-click in Finder to start MOHAN: the API server (background) and the desktop app.
# Both are Rust programs built with Cargo. Logs and process IDs are kept in .run/ inside the project folder.
set -u
cd "${0:A:h}" || exit 1
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

ROOT="$PWD"
RUN="$ROOT/.run"
API_URL="http://127.0.0.1:4310"
mkdir -p "$RUN"

fail() { echo; echo "✕ $1"; echo; echo "Press any key to close this window."; read -k1 -s; exit 1; }
alive() { [[ -f "$1" ]] && kill -0 "$(cat "$1")" 2>/dev/null; }
healthy() { curl -sf --max-time 2 "$API_URL/v1/health" >/dev/null; }

echo "MOHAN — starting…"
command -v cargo >/dev/null || fail "Rust (cargo) was not found. Install it from https://rustup.rs, then try again."

# Build (or update) both programs. Unchanged code rebuilds in seconds; the very first build takes a few minutes.
echo "• Building MOHAN (first time takes a few minutes)…"
cargo build --release -p mohan-api -p mohan-desktop >"$RUN/build.log" 2>&1 || { tail -20 "$RUN/build.log"; fail "Build failed — see .run/build.log"; }

# 1. API server (uses an embedded development PostgreSQL in .data/postgres unless DATABASE_URL is set;
#    the first start downloads PostgreSQL once)
if healthy; then
  echo "• API already running at $API_URL"
else
  echo "• Starting API server…"
  nohup "$ROOT/target/release/mohan-api" >>"$RUN/api.log" 2>&1 &
  echo $! >"$RUN/api.pid"
  disown
  for i in {1..120}; do healthy && break; sleep 1; done
  healthy || { tail -15 "$RUN/api.log"; fail "API did not start — see .run/api.log"; }
  echo "• API ready at $API_URL"
fi

# 2. Desktop app
if alive "$RUN/desktop.pid"; then
  echo "• Desktop app is already open"
else
  echo "• Opening desktop app…"
  nohup "$ROOT/target/release/mohan-desktop" >>"$RUN/desktop.log" 2>&1 &
  echo $! >"$RUN/desktop.pid"
  disown
fi

echo
echo "✓ MOHAN is open. Use 'Close MOHAN.command' to stop everything."
echo "  You can close this window."
