# MOHAN — Medical ring Med1 (Emergency, Trauma, Burns, ACLS) — Increment report

> **Note (2026-11-14):** MOHAN has since been rewritten in Rust; file names and test counts below refer to the TypeScript implementation. See [03-rust-rewrite.md](03-rust-rewrite.md).

Date: 2026-11-06 · Subdivisions: **Med1a, Med1b, Med1c, Med1d, Edu3d** (catalogue Phase 3, delivered early at the hospital's request) plus minimal **Adm1a** patient identity.

> Development build, synthetic data. Clinical rules are encoded from the supplied guidelines but **every protocol starts as `in_review`**. Nothing here is clinically validated. A clinical-governance approver must review each protocol in the Edu3d registry before clinical use.

## 1. Sources supplied and how they were used

| Source (supplied PDF/HTML) | Used for | Notes |
| --- | --- | --- |
| **STG — Management of Burns 2025** (Dte.GHS, MoHFW India) | TBSA, care level / referral, burn fluids (Modified Brooke/Safdarjung, Modified Parkland, paediatric), sepsis screen, depth table, primary-survey checklist | Primary burns source |
| **STG — Trauma Management** (Dte.GHS, MoHFW India; incl. ATLS 11 update table) | ED triage RED/YELLOW/GREEN, xABCDE, shock class & resuscitation response, GCS (revised, NT), MTP, injury pathways, transfer checklist, geriatric SBP <110 | Primary trauma/triage source |
| **Standard Treatment Protocol of Emergency Health Service Package** (MoHP **Nepal**) | ED ABCDE checklist, oxygen guide, shock heart-rate bands, alternative burn-fluid protocol | Nepal document — flagged for local adoption review |
| **ACLS Provider Handbook 2020–2025** (Disque) | Adult arrest prompts, bradycardia/tachycardia/post-ROSC cards, drug reference, H's & T's | Copyrighted; only structured parameters stored |
| Earlier HTML apps (ACLS, Burns, Trauma, Emergency dashboard) | UX inspiration and cross-check of extracted values | Logic re-implemented, tested and source-cited |

### Discrepancies found in the sources (recorded in the registry for the reviewer)

1. **Lund–Browder table:** the converted Burns STG values do not total 100% (adult column gives 38%). MOHAN uses standard published values, and a test checks that every age band totals exactly 100%. The reviewer must confirm these against the printed STG.
2. **Burn fluids, India vs Nepal:** the paediatric coefficient is 2 mL/kg/%TBSA in the STG and 3 mL/kg/%TBSA in the STP. The adult trigger is >15% any partial thickness (STG) vs >20% deep/full thickness (STP). The server lets only one of these families be approved at a time.
3. **Modified Brooke maintenance:** the STG text says DNS 2500 mL/day, but its table says 50 mL/kg/day. The clinician has to choose one explicitly.
4. **Triage scope:** the STG triage criteria are trauma-specific. For medical patients MOHAN applies only the ABCD-instability criteria and never auto-assigns YELLOW or GREEN. A licensed general triage system (ESI/MTS) is still needed.
5. **"PLS" (spec Med1d):** the supplied material has no paediatric arrest algorithm. The paediatric code runner times cycles but shows no drug or energy prompts.

## 2. What works

| Area | Behaviour |
| --- | --- |
| **Med1a registration** | Known or unknown patients (alias such as "Unknown female 0002"), estimated age, provisional UHID, arrival mode, MLC and mass-casualty flags. Never requires payment. Idempotent. |
| **Med1a triage** | Live protocol suggestion with reasons. Missing vitals are listed and never assumed normal. Under-triaging needs a documented reason (DB-enforced). Reassessment history is kept. Patients are auto-moved to the red/yellow/green area. |
| **Med1a board & flow** | Board refreshes every 15 s. RED first, then untriaged, YELLOW, GREEN. Live waiting times with over-target warnings. MLC, MTP, CODE, burn-level and open-task flags. Area and doctor moves use optimistic versioning. Treating before triage needs a reason. |
| **Disposition** | Doctor decision (admit, OT, transfer, discharge, LAMA, absconded, death) is kept separate from actual departure. Admit creates an Adm1a task, OT a Med3b task, death an Adm1b task. Departure creates an Mnt3a bay-cleaning task. The episode is read-only afterwards. |
| **MLC** | Creates an Adm1b task in "requested" state. MOHAN never marks police intimation as done. |
| **Checklists** | ABCDE (STP), xABCDE, transfer, burn primary survey. Each item is recorded as done / N/A / not done, with author and time. |
| **Med1b trauma** | GCS with NT handling and the under-4 verbal scale. GCS starts unassessed — no default. Shock class from blood loss, base deficit and HR, with contributing criteria shown. Resuscitation-response guidance and injury-pathway cards. |
| **MTP** | Doctor-only activation and deactivation, each with a reason. Creates an **emergency** task for the blood bank (Med4c). Only one active MTP per patient. |
| **Med1c burns** | Region picker (Rule of Nines, or Lund–Browder by age band) with depth and fraction per region, plus palms. No double counting. Erythema excluded. Live TBSA and care-level preview. |
| **Burn fluids** | Kept as three separate records: (1) **estimate**, whose inputs, protocol version, time since burn and fluid already given are all stored; (2) **order**, which a doctor authorizes only when the protocol is *approved* and the estimate is under 60 min old; (3) **administration** log, voided with a reason. |
| **Burn sepsis screen** | ≥3 of 6 criteria; the platelet criterion counts only from day 3. |
| **Med1d code runner** | Monotonic timer; one accountable scribe, with take-over requiring a reason; quick-action grid. Prompts are reminders only: 2-min rhythm check, shock, epinephrine 3–5 min window, amiodarone 300 then 150, ETCO₂, H's & T's. Each event has a client ID (idempotent retries) and a local queue that survives disconnection and reload, shown as "NOT YET SAVED". Back-entry needs a reason; entries are voided rather than deleted. End outcome, printable summary, and debrief, which creates an Edu2d task. Practice mode sends nothing to the server. |
| **Edu3d registry** | 18 protocols and 4 checklists, each with source, pages, licence, review notes and status. Only clinical governance (`cmo.demo`) can approve, with a note and review date. Conflicting burn-fluid families are blocked. Retire supported. |

## 3. Verification (2026-11-06)

| Check | Result |
| --- | --- |
| Clinical-rule tests (worked examples, boundaries, missing inputs, populations) | **27/27** |
| API tests incl. new `med1.test.ts` (15 end-to-end workflow tests) | **47/47** |
| IPC contract tests (52 allowlisted ops, path-injection, body-size) | **6/6** |
| Taxonomy validator, typecheck (3 packages), `npm audit` | pass · 0 errors · 0 vulnerabilities |
| Real Electron walk-through against the live API with synthetic cases | Board, burns (36% TBSA), fluid estimate (hand-verified), trauma with active MTP, code runner as viewer and as scribe all rendered and behaved correctly |

Bugs found and fixed while verifying:
- A constraint rejected superseded burn estimates.
- Burn assessments and MTP events reused episode versions in the outbox.
- The GCS defaulted to 15, a reassuring default the spec forbids.
- The board's flag column was misaligned.

## 4. Not done / limits

- **Clinical approval:** all protocols are `in_review`. Burn fluid orders stay blocked until clinical governance approves a protocol.
- **Observations:** no hourly urine-output or vitals charting yet (Med3a nursing), so fluid response is not trended.
- **Patient identity:** minimal. No duplicate-candidate search or merge (Phase 2 MPI).
- **Downtime:** the code event queue uses renderer `localStorage`, which is not encrypted. Acceptable for a dev build; production needs OS-protected storage.
- **Not built:** Emergency STP condition protocols (respiratory, cardiac, toxicology, etc.), nutrition calculators and burn rehabilitation.
- **Testing gaps:** no Windows testing, no load testing, and PostgreSQL concurrency is untested on a real server.

## 5. Demo accounts (synthetic)

`nurse.demo` (triage, burns, code scribe) · `dr.demo` / `dr2.demo` (disposition, MTP, fluid authorization) · `cmo.demo` (approve protocols) · `bb.demo` (blood bank queue) · `mrd.demo` (MLC queue) · `hk.demo` (cleaning queue). Password: see `apps/api/src/db/seed.ts`.
