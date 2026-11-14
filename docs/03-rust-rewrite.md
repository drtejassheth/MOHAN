# MOHAN — Rust rewrite (ADR R-01)

**Decision (2026-11-14):** at the product owner's direction, MOHAN is implemented entirely in Rust. This
replaces the TypeScript stack recorded in the Phase 0 blueprint and Phase 1 report (Electron + React desktop,
Fastify API, PGlite for development). The specification's architecture is otherwise unchanged: central
PostgreSQL, thin desktop clients that never touch the database, default-deny server authorization,
append-only hash-chained audit, transactional outbox, idempotent writes, clinical-content governance.

## Mapping

| Before (TypeScript) | Now (Rust) | Notes |
| --- | --- | --- |
| `packages/shared` | `crates/mohan-core` | Same rules, same wording; 28 clinical tests ported case-for-case. The desktop now computes live previews (triage, TBSA, care level, GCS, shock, ACLS prompts) with the same code the server re-applies. |
| `apps/api` (Fastify, `pg`) | `crates/mohan-api` (axum, `tokio-postgres`) | Same routes, status codes, error shape and SQL migrations (byte-identical, so checksums match). Password hashes keep the `scrypt$N$r$p$salt$hash` format. |
| PGlite (in-process PostgreSQL/WASM) | `postgresql_embedded` | Real PostgreSQL binaries, downloaded once and hash-verified, run as a child process for development and tests. Production still uses `DATABASE_URL`. |
| `apps/desktop` (Electron + React) | `crates/mohan-desktop` (Dioxus desktop) | Same screens and stylesheet. The UI is Rust code rendered in the system web view; no JavaScript application code runs in it. |
| `scripts/validate-taxonomy.mjs` | `validate-taxonomy` binary in `mohan-core` | Output and traceability matrix identical. |

## Security baseline (replaces the Electron ARCH-03 controls)

- The bearer token is held only in the desktop process's memory (`api.rs`), never written to disk and never
  exposed to the web view's JavaScript; the UI logic itself is compiled Rust.
- The web view loads only the bundled UI; there is no remote content, no Node integration and no IPC surface
  to allowlist. Static icons are the only raw markup injected.
- All authorization stays on the server; the client hides controls for display only.
- Context menu is disabled in release builds; developer tools are debug-only.
- Blocking `confirm()`/`prompt()` dialogs were replaced with in-page confirmations and reason boxes.
- The code runner's offline event queue moved from `localStorage` to
  `~/Library/Application Support/MOHAN/code-<id>-pending.json` and is removed once the server acknowledges it.

## Verification (2026-11-14)

| Check | Result |
| --- | --- |
| `cargo test --workspace` | catalog 2/2 · clinical 28/28 · API unit 2/2 · API end-to-end 40/40 |
| Taxonomy validator | OK 4/16/64; traceability matrix regenerated unchanged |
| Live run: API + desktop via `Open MOHAN.command` / `Close MOHAN.command` | starts, serves, shuts down (embedded PostgreSQL stopped) |
| Desktop walk-through (scripted, `MOHAN_SMOKE_DIR`) | command centre (dark/light), ED board, episode triage/trauma/burns/flow, protocol registry, practice code runner; triage recorded through the UI and confirmed on the server |

The API test suite merges a few TypeScript cases that shared state (the four catalog-constraint cases run as
one scenario), so the scenario count is 40 rather than 47; every original assertion is still checked.

## Known differences

- Development data from the old PGlite database (`apps/api/.data/pglite`) is not migrated; the Rust server
  seeds a fresh synthetic database in `.data/postgres`.
- Pages render in the operating system's web view (WebKit on macOS) instead of Electron's Chromium.
