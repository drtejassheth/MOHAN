# MOHAN — Phase 1 Foundation Report

> **Note (2026-11-14):** MOHAN has since been rewritten in Rust; this report records the TypeScript implementation as verified at the time. See [03-rust-rewrite.md](03-rust-rewrite.md) for the current stack and verification.

Date: 2026-11-05 · Scope: spec §16 Phase 1 (Foundation) · Subdivisions: Adm3a, Adm3c, Adm3d, Adm4a

## 1. Delivered behaviour

| Area | Owner | What works (persisted, server-enforced) |
| --- | --- | --- |
| Ring catalog | Adm3c | 4×4×4 catalog seeded into `ring` / `ring_division` / `ring_subdivision`. CHECK + UNIQUE constraints make a fifth ring/division/subdivision or a wrong parent impossible; `mohan_validate_catalog()` proves completeness. Same catalog drives navigation, permissions, task routing and outbox `origin_code`/`target_code` FKs. |
| Org scope | Adm1a | Organization → facility → building → department → ward → room → bed, hierarchy enforced by trigger. |
| Identity & sessions | Adm3a | Dev-local sign-in (scrypt), opaque tokens stored hashed, 8 h absolute / 30 min idle expiry, lockout after 5 failures, identical error for unknown user vs bad password, roles granted **per facility**. |
| Authorization | Adm3a | Default-deny, server-side on every route; permission codes prefixed by owning subdivision (`Adm4a:item.create`, `Mnt3a:queue.work`); every denial audited. Sysadmin has no automatic clinical access. |
| Break-glass | Adm3a | Clinical roles only; reason ≥ 10 chars; scoped to one patient; ≤ 60 min (DB CHECK); red banner in UI; every action under it tagged in audit; review queue; self-review blocked. |
| Audit | Adm3d | Append-only (UPDATE/DELETE/TRUNCATE blocked by triggers), hash-chained with serialized chain head, written in the same transaction as each mutation; reads of the audit log are audited; `/v1/audit/verify` detects tampering by privileged users who disable triggers. |
| Idempotency | Adm3c | `Idempotency-Key` required on creates; key claimed in-transaction; replay returns the original response; key reuse with a different body → 409. |
| Outbox / inbox | Adm3c | Events written in the business transaction with the full FLOW-01 envelope; relay delivers at-least-once; consumer inbox makes redelivery a no-op; bounded exponential retry → dead-letter; per-aggregate ordering; health reports `degraded` when anything is dead-lettered. |
| Cross-ring tasks | Adm3c | Tasks routed between subdivision codes; create requires work rights in the origin, progress requires work rights in the target; documented state machine; reasons required for fail/cancel/compensate; optimistic versioning (409 on stale); full transition history; notifications via outbox consumer. |
| Item master | Adm4a | Facility-scoped item master with validation, idempotent create, event + audit. |
| Desktop shell | Adm3c | See §3. |

## 2. Architecture decisions (Phase 1)

| ADR | Decision | Reason / consequence |
| --- | --- | --- |
| 1-01 | **Fastify** instead of NestJS | Spec allows "comparably structured TypeScript framework". Fastify + explicit module folders keeps the transaction/outbox/audit pattern visible with less framework magic. Revisit if the team prefers NestJS DI. |
| 1-02 | **PGlite for dev/CI, `pg` for real PostgreSQL** | No PostgreSQL/Docker on the build machine. PGlite is real PostgreSQL 17 compiled to WASM, so the same SQL, constraints and triggers run. Production must set `DATABASE_URL`. PGlite is single-connection, so concurrency behaviour (row locks, `ON CONFLICT` races) still needs testing against real PostgreSQL. |
| 1-03 | **Dev-local identity** | No IdP available. Login is isolated in `platform/auth.ts`; replacing it with OIDC authorization-code + PKCE leaves session resolution and authorization unchanged. UI labels the build "DEV-LOCAL IDENTITY". |
| 1-04 | **Token only in Electron main memory** | Renderer never receives it (verified by smoke test); closing the app ends the session — appropriate for shared workstations. |
| 1-05 | **Single outbox relay per deployment** | Inbox dedupe makes duplicate relays safe but wasteful; multi-relay with `FOR UPDATE SKIP LOCKED` is deferred. |
| 1-06 | Dependencies pinned to releases ≥ 2 weeks old, **except Electron 44.10.2** | 44.9.0 carried advisory GHSA-jr5w-w6x2-84p9 (compromised eMudhra intermediates — an Indian CA), so the patched build was taken. `npm audit`: 0 vulnerabilities. |

## 3. Electron security baseline (ARCH-03)

- `contextIsolation`, `sandbox`, `nodeIntegration:false`, `webSecurity`, devtools off when packaged.
- Renderer served from a private `app://mohan` scheme with path-traversal guard, CSP header + meta (`connect-src 'none'`), `nosniff`.
- Navigation, redirects, new windows and `<webview>` denied; all permission requests/checks denied.
- Preload exposes exactly `invoke`, `onStatus`, `onSessionEnded`.
- IPC: sender frame must be `app://mohan` **and** the main window; operation must be on the allowlist; arguments validated by strict Zod schemas; routes are fixed in `ipc-contract.ts` (renderer cannot choose a URL).
- Network failures surface as "Server unreachable — not saved", never as success; connection pill shows last good sync and outbox failures.

**Not yet done:** code signing, auto-update with signature verification and staged rollout, packaged installer, OS credential storage (not needed while tokens are memory-only), update guard for active code events/eMAR.

## 4. Verification actually performed (2026-11-05)

| Check | Command | Result |
| --- | --- | --- |
| Taxonomy validator (+ negative test with Med1e/Mnt5) | `npm run validate:taxonomy` | OK 4/16/64; bad catalog rejected |
| Typecheck | `npm run typecheck` | 0 errors (shared, api, desktop) |
| API tests (in-memory PostgreSQL) | `npm -w @mohan/api test` | **32/32 passed** |
| IPC contract tests | `npm -w @mohan/desktop test` | **5/5 passed** |
| Live API | `npm run api:dev` | migrations applied, seed loaded, `/v1/health` = ok |
| Electron smoke (real Electron 44.10.2 → live API) | `npm -w @mohan/desktop run smoke` | no `require`/`process` in renderer; bridge = 3 functions; CSP blocks direct fetch; forged op and bad args rejected; login OK; token not visible to renderer; session restored after reload; Adm4a screen rendered |

Spec acceptance criteria covered (Phase 1 portion): **#9** server-side authz incl. forged requests, **#10** break-glass, **#15** (audit immutability precursor), **#17** cross-facility denial, **#19** taxonomy. Bugs found and fixed while testing: relay delayed ordered events by one cycle; PGlite data dir not created on first run; smoke script syntax; status not pushed before first page load.

Not tested: Windows (developed on macOS), real PostgreSQL concurrency, load/performance targets, failover/restore.

## 5. Feature-status register

| Function | Status |
| --- | --- |
| Ring catalog, navigation, permission codes | **Working** |
| Sign-in / sessions / lockout | **Working — dev-local identity only**; OIDC + MFA pending IdP |
| Authorization, facility scope, break-glass + review | **Working** |
| Audit log + chain verification | **Working**; WORM/off-site retention pending infra |
| Outbox, inbox, retries, dead-letter | **Working**; authorized replay UI deferred |
| Cross-ring tasks + notifications | **Working** |
| Item master (Adm4a) | **Working** (items only; vendor/manufacturer/contract masters deferred) |
| Chart endpoint (Med2a) | **Placeholder** — access-policy check only, no clinical content |
| Everything in Phase 2–7 | **Planned** |

## 6. Next backlog slice — Phase 2 "OPD minor procedure with consumable"

1. Adm1a: patient + identifier tables, UHID generation, duplicate-candidate search (no auto-merge), encounter open.
2. Med2a: consultation note with signed versions/addenda, order + procedure record.
3. Adm4c/d: stock ledger with batch/FEFO, idempotent issue linked to procedure.
4. Adm2a/b: versioned tariff, charge from consumption event (exactly once), invoice, payment.
5. Mnt3a: room-cleaning task from procedure-completed event, supervisor verification.
6. Edu4a/b: approved leaflet registry, assignment with language, print.
7. Tests: acceptance #1, #2, #8 and a full four-ring trace by correlation ID.

Decisions needed from you before or during Phase 2: identity provider, UHID format, whether MOHAN keeps its own ledger, and a real PostgreSQL host for concurrency testing.
