# MOHAN — Multi-Operative Hospital Administration Network

Connected hospital operations platform organised as four process rings (Medical, Maintenance,
Administration, Education) × 4 divisions × 4 subdivisions (a–d).

> **Status: development build** — Phase 1 foundation plus the Medical-ring emergency modules (ED triage/board,
> trauma & MTP, burns, ACLS code runner, protocol registry). Synthetic data only; protocols await clinical-governance
> approval. See [docs/01-phase1-foundation.md](docs/01-phase1-foundation.md) and [docs/02-med1-emergency.md](docs/02-med1-emergency.md).

## Layout

| Path | What |
| --- | --- |
| `taxonomy/catalog.json` | The fixed 4×4×4 ring catalog (single source of truth) |
| `packages/shared` | Catalog, permission codes, Zod DTO schemas, event envelope, task state machine |
| `apps/api` | Fastify API (modular monolith), PostgreSQL migrations, audit, outbox, auth |
| `apps/desktop` | Electron client: hardened main process, sandboxed preload, React renderer |
| `docs/` | Phase 0 blueprint, Phase 1 report, traceability matrix |

## Quick start on macOS

Double-click **`Open MOHAN.command`** in Finder. It installs dependencies on first run, starts the
API in the background, rebuilds and opens the desktop app. Double-click **`Close MOHAN.command`** to
shut both down cleanly. Logs are in `.run/` (`api.log`, `desktop.log`, `build.log`).

If macOS blocks the file the first time, right-click it → **Open**.

## Run it manually (macOS / Windows / Linux, Node ≥ 22)

```bash
npm install
```

```bash
npm run api:dev
```

The API listens on `http://127.0.0.1:4310`. With no `DATABASE_URL` it uses an embedded
PostgreSQL (PGlite) in `apps/api/.data/pglite` and seeds synthetic data. In a second terminal:

```bash
npm run desktop:build && npm run desktop:start
```

Synthetic dev accounts (e.g. `store.demo`, `nurse.demo`, `hk.demo`, `dr.demo`, `auditor.demo`,
`admin.demo`) and their shared dev password are defined in `apps/api/src/db/seed.ts`.

To use a real PostgreSQL server instead:

```bash
DATABASE_URL=postgres://mohan:***@db-host:5432/mohan MOHAN_SEED=1 npm run api:dev
```

## Verify

```bash
npm run typecheck && npm test
```

Runs the taxonomy validator, 27 clinical-rule tests, 47 API tests (against in-memory PostgreSQL) and 6 IPC contract tests.
Electron end-to-end smoke test (needs the API running):

```bash
npm -w @mohan/desktop run smoke
```
