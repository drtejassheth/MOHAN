#!/bin/zsh
# Double-click in Finder to start MOHAN: the API server (background) and the desktop app.
# Logs and process IDs are kept in .run/ inside the project folder.
set -u
cd "${0:A:h}" || exit 1
export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

ROOT="$PWD"
RUN="$ROOT/.run"
API_URL="http://127.0.0.1:4310"
mkdir -p "$RUN"

fail() { echo; echo "✕ $1"; echo; echo "Press any key to close this window."; read -k1 -s; exit 1; }
alive() { [[ -f "$1" ]] && kill -0 "$(cat "$1")" 2>/dev/null; }
healthy() { curl -sf --max-time 2 "$API_URL/v1/health" >/dev/null; }

echo "MOHAN — starting…"
command -v node >/dev/null || fail "Node.js was not found. Install Node 22 or newer, then try again."

if [[ ! -d node_modules ]]; then
  echo "• First run: installing dependencies (this takes a minute)…"
  npm install >"$RUN/install.log" 2>&1 || fail "npm install failed — see .run/install.log"
fi

# 1. API server
if healthy; then
  echo "• API already running at $API_URL"
else
  echo "• Starting API server…"
  (cd apps/api && nohup node --import tsx src/server.ts >>"$RUN/api.log" 2>&1 & echo $! >"$RUN/api.pid")
  for i in {1..60}; do healthy && break; sleep 1; done
  healthy || { tail -15 "$RUN/api.log"; fail "API did not start — see .run/api.log"; }
  echo "• API ready at $API_URL"
fi

# 2. Desktop app (rebuilt each time so code changes are picked up; takes ~2 s)
if alive "$RUN/desktop.pid"; then
  echo "• Desktop app is already open"
else
  echo "• Building desktop app…"
  npm run desktop:build >"$RUN/build.log" 2>&1 || fail "Desktop build failed — see .run/build.log"
  echo "• Opening desktop app…"
  nohup node_modules/.bin/electron apps/desktop >>"$RUN/desktop.log" 2>&1 &
  echo $! >"$RUN/desktop.pid"
  disown
fi

echo
echo "✓ MOHAN is open. Use 'Close MOHAN.command' to stop everything."
echo "  You can close this window."
