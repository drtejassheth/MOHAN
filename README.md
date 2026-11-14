# MOHAN — Multi-Operative Hospital Administration Network

Connected hospital operations platform organised as four process rings (Medical, Maintenance,
Administration, Education) × 4 divisions × 4 subdivisions (a–d).

> **Status: development build** — Phase 1 foundation plus the Medical-ring emergency modules (ED triage/board,
> trauma & MTP, burns, ACLS code runner, protocol registry). Synthetic data only; protocols await clinical-governance
> approval. Written entirely in **Rust** (see [docs/03-rust-rewrite.md](docs/03-rust-rewrite.md)).

## Layout

| Path | What |
| --- | --- |
| `taxonomy/catalog.json` | The fixed 4×4×4 ring catalog (single source of truth) |
| `crates/mohan-core` | Shared domain: catalog, permission codes, request schemas, task state machine, clinical rules (triage, GCS, shock, burns TBSA/fluids/sepsis, ACLS prompts, checklists, protocol registry), `validate-taxonomy` tool |
| `crates/mohan-api` | API server (axum + PostgreSQL): migrations, hash-chained audit, outbox, idempotency, authz, Med1/Edu3d modules |
| `crates/mohan-desktop` | Desktop client (Dioxus): sign-in, command centre, ring navigation, ED board, episode workspace, burns, code runner |
| `docs/` | Phase 0 blueprint, phase reports, traceability matrix |

## Quick start on macOS

Double-click **`Open MOHAN.command`** in Finder. It builds the two programs (the first build takes a few
minutes), starts the API in the background and opens the desktop app. Double-click **`Close MOHAN.command`**
to shut both down cleanly. Logs are in `.run/` (`build.log`, `api.log`, `desktop.log`).

If macOS blocks the file the first time, right-click it → **Open**. Requires Rust (https://rustup.rs).

## Run it manually (macOS / Windows / Linux, Rust ≥ 1.85)

```bash
cargo run --release -p mohan-api
```

The API listens on `http://127.0.0.1:4310`. With no `DATABASE_URL` it starts an embedded development
PostgreSQL in `.data/postgres` (downloaded once, hash-verified, by `postgresql_embedded`) and seeds
synthetic data. In a second terminal:

```bash
cargo run --release -p mohan-desktop
```

Synthetic dev accounts (e.g. `store.demo`, `nurse.demo`, `hk.demo`, `dr.demo`, `auditor.demo`,
`admin.demo`, `master.demo`) and their shared dev password are defined in `crates/mohan-api/src/seed.rs`.

To use a real PostgreSQL server instead:

```bash
DATABASE_URL=postgres://mohan:***@db-host:5432/mohan MOHAN_SEED=1 cargo run --release -p mohan-api
```

## Verify

```bash
cargo test --workspace
```

Runs the catalog checks, 28 clinical-rule tests, and 40 end-to-end API scenarios (each against its own
throw-away embedded PostgreSQL). Regenerate the traceability matrix with:

```bash
cargo run -p mohan-core --bin validate-taxonomy -- taxonomy/catalog.json --matrix docs/traceability-matrix.csv
```
