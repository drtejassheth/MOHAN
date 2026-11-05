# MOHAN — Phase 0 Blueprint

**MOHAN — Multi-Operative Hospital Administration Network**
Status: Phase 0 draft (specification only). Nothing here is clinically validated, legally compliant, certified, or production ready.
Date: 2026-11-05 · Catalog: `taxonomy/catalog.json` v0.1.0

---

## 0. Assumed context

| Item | Assumption (to confirm before production) |
| --- | --- |
| Jurisdiction | India first; jurisdiction packs configurable |
| Site | One multispecialty hospital, optional teaching + occupational health; org → facility → building → department → ward → room → bed modelled from day one |
| Size (planning only) | 200 beds, 100 concurrent sessions, 1,000 OPD visits/day |
| Clients | Electron on Windows first; Linux/macOS kept compatible, not claimed |
| Network | LAN to a central app server; clinical work continues without internet |
| Locale | English UI; Hindi, Gujarati next; INR; Asia/Kolkata display; UTC instants stored |
| Identity | UHID ≠ internal patient ID ≠ ABHA ≠ external IDs; unknown/unidentified patients supported |

---

## 1. Four-ring module map (4 × 4 × 4)

The authoritative register is `taxonomy/catalog.json`, checked by `scripts/validate-taxonomy.mjs` (rejects any fifth ring, division, or subdivision).

| Ring | Division | a | b | c | d |
| --- | --- | --- | --- | --- | --- |
| **Medical** | Med1 Emergency | Triage & ED flow | Trauma & MTP | Burns | Code runners |
| | Med2 OPD/preventive/remote | OPD + shared clinical workspace | Occupational health | IPC & stewardship | Telemedicine/RPM |
| | Med3 IPD & procedural | IPD, nursing, eMAR, discharge | OT/anesthesia/PACU | Labor & newborn | Dialysis/chemo/rehab |
| | Med4 Diagnostics & support | LIS | RIS/PACS | Pharmacy & blood bank | Clinical nutrition |
| **Maintenance** | Mnt1 Instrument & sterile | Asset registry | **Shared work-order engine**, PM/calibration | CSSD processing | CSSD release/recall |
| | Mnt2 Mechanical & fleet | Medical gas | HVAC/pressure/water | DG mechanical | Ambulances |
| | Mnt3 Civil & environmental | Housekeeping & bed turnaround | BMW waste | Linen | Kitchen |
| | Mnt4 Electrical | Mains/AMF | UPS | Group 2 / LIM | Earthing & thermography |
| **Administration** | Adm1 HR, logistics, governance | Registration/MPI/ADT/mortuary | MRD/MLC/statutory | HR/roster/privileges | Staff occ. health |
| | Adm2 Finance | Charges/tariffs | Payments/deposits | Insurance/TPA | Payouts/GL boundary |
| | Adm3 Information systems | IAM/SSO/break-glass | Interop (FHIR/ABDM/HL7/DICOM) | Infra/recovery/helpdesk | Security/audit |
| | Adm4 Purchase & stores | Masters | Procurement | **Stock ledger**/FEFO | Issue/consumption/charge link |
| **Education** | Edu1 Training | CME | Competency | Residency logbooks | M&M / case library |
| | Edu2 Simulation | Scenarios | Isolation safeguards | Instructor controls | Debrief/scoring |
| | Edu3 Research & reference | Study registry | De-identified datasets | Research audit | **SOP/protocol library** |
| | Edu4 Patient literacy | Approved content | Assignment/language | Print/digital delivery | Teach-back |

### Shared platform capabilities (not extra rings — owned by existing subdivisions)

| Capability | Owning subdivision |
| --- | --- |
| Identity, RBAC/ABAC, sessions, break-glass | Adm3a |
| Audit log, threat detection | Adm3d |
| Task engine, outbox/inbox, notifications, health/status | Adm3c |
| Integration gateway, terminology | Adm3b |
| Patient identity / MPI / encounter shell | Adm1a |
| Shared clinical chart | Med2a |
| Work orders (all maintenance) | Mnt1b |
| Stock movement ledger (all stock types) | Adm4c |
| Clinical-content registry (calculators, protocols) | Edu3d |
| Configuration versioning, ring catalog | Adm3c |

---

## 2. Architecture

### 2.1 Two structures that must not be confused

- **Process rings** (Medical/Maintenance/Administration/Education) are *business domains* → backend modules, permissions, navigation.
- **Electron processes** (main / preload / renderer / utility) are *runtime isolation boundaries* on the workstation. Every ring's UI runs in the same sandboxed renderer; no ring gets Node access.

### 2.2 Deployment topology

```mermaid
flowchart LR
  subgraph WS[Workstation - Electron]
    R[Renderer<br/>React, sandboxed,<br/>no Node] -->|contextBridge typed API| P[Preload]
    P -->|validated IPC| M[Main process<br/>window/nav policy,<br/>OS keychain, updates]
    M --> U[Utility process<br/>printer/scanner/serial]
  end
  M -->|HTTPS + OIDC token| API
  subgraph SRV[Hospital LAN server]
    API[MOHAN API<br/>NestJS modular monolith] --> DB[(PostgreSQL primary)]
    DB -. streaming replication .-> SB[(Standby)]
    API --> OBJ[(Encrypted object store)]
    W[Workers: outbox relay,<br/>escalations, reports] --> DB
    IG[Integration gateway<br/>HL7/ASTM/DICOM/FHIR] --> DB
  end
  IDP[OIDC IdP] --- API
  IG -.-> EXT[ABDM, payers, PACS, analyzers]
```

Hard rules: clients never hold DB credentials or the only copy of a record; no shared SQLite on a network drive; renderer has `nodeIntegration:false`, `contextIsolation:true`, `sandbox:true`, strict CSP, navigation/window/permission allowlists.

### 2.3 Key tradeoffs

| Decision | Choice | Why / cost |
| --- | --- | --- |
| Backend shape | Modular monolith, one DB, schema-per-ring-module | Transactional integrity across bed/stock/charge; split later along module boundaries. Cost: discipline needed to stop cross-module table writes (enforced by DB roles + lint). |
| Events | Transactional outbox in PostgreSQL, at-least-once, idempotent inbox | No broker to operate in Phase 1; swap relay for a broker later without changing producers. |
| Offline | Server-confirmed writes only; encrypted read cache + drafts + code-timer local journal | Avoids multi-master clinical conflicts. Cost: manual downtime forms for eMAR/transfusion/stock. |
| Replication | Sync standby on LAN for RPO≈0 on acknowledged commits *for tested failures*; async off-site | Sync adds write latency and blocks if standby lost — needs `synchronous_standby_names` policy and a degrade procedure. |
| UI | React + Vite + accessible primitives, 1366×768 first | Matches hospital hardware. |

---

## 3. Initial entity model and authority boundaries

```mermaid
erDiagram
  ORGANIZATION ||--o{ FACILITY : has
  FACILITY ||--o{ LOCATION : contains
  LOCATION ||--o{ BED : contains
  PATIENT ||--o{ PATIENT_IDENTIFIER : has
  PATIENT ||--o{ ENCOUNTER : has
  ENCOUNTER ||--o{ CLINICAL_ORDER : contains
  ENCOUNTER ||--o{ BED_ASSIGNMENT : uses
  BED ||--o{ BED_ASSIGNMENT : "max 1 active"
  BED ||--o{ CLEANING_TASK : requires
  CLINICAL_ORDER ||--o{ PROCEDURE : fulfils
  PROCEDURE ||--o{ STOCK_MOVEMENT : consumes
  STOCK_MOVEMENT }o--|| BATCH : of
  PROCEDURE ||--o{ CHARGE : generates
  CHARGE }o--|| INVOICE : "posted on"
  ENCOUNTER ||--o{ EDUCATION_ASSIGNMENT : receives
  TASK }o--|| RING_SUBDIVISION : "routed to"
  OUTBOX_EVENT }o--|| RING_SUBDIVISION : "origin"
```

| Aggregate | Sole writer | Key invariant (DB-enforced where possible) |
| --- | --- | --- |
| Patient, Identifier, MergeHistory | Adm1a | UHID unique per facility; merges never automatic |
| Encounter, BedAssignment | Adm1a (ADT) | Partial unique index: one active assignment per bed |
| Bed readiness state | Mnt3a | Allocatable only when `ready`; transitions via state table |
| ClinicalNote, Order, Allergy | Med2a (+ owning Med module) | Signed versions immutable; addenda only |
| StockMovement | Adm4c | Unique `(source_type, source_id, line)` → no double deduction; balance ≥ 0 per batch with row lock |
| Charge, Invoice, Payment | Adm2a/b | Unique idempotency key per charge source; NUMERIC(14,2) money; posted = append-only, reversals only |
| Task, Outbox, Inbox, Audit | Adm3c / Adm3d | Outbox written in same tx; inbox `(consumer, event_id)` unique; audit append-only + hash chain |
| ContentVersion (calculators/SOPs) | Edu3d | Only `approved` + within effective period can be used outside demo mode |

Every event carries: `event_id, type, schema_version, occurred_at, recorded_at, org_id, facility_id, aggregate_id, aggregate_version, actor_ref, correlation_id, causation_id, origin_code, target_code` and a minimal payload.

---

## 4. Workflows

### 4.1 Industrial burn patient (FLOW-02) — Phase 3+ target, synthetic data only

```mermaid
sequenceDiagram
  participant ED as Med1a/Med1c
  participant ADT as Adm1a
  participant MLC as Adm1b
  participant OT as Med3b
  participant CSSD as Mnt1c/d
  participant ST as Adm4c/d
  participant FIN as Adm2a/c
  participant HK as Mnt3a
  participant EDU as Edu3d/Edu4
  ED->>ADT: provisional registration (unknown ID allowed)
  ADT-->>MLC: task: MLC review (created, NOT completed)
  ED->>EDU: show approved burn reference card (version shown)
  ED->>ED: TBSA (no double count), clinician-approved plan
  ED->>OT: authorized procedure request
  OT->>CSSD: reserve validated tray (failed loads blocked)
  OT->>ST: reserve consumables
  ADT-->>FIN: pre-auth work opened (never blocks stabilization)
  OT->>ST: actual consumption (idempotent)
  ST-->>FIN: ConsumableIssued → one charge
  ED->>ADT: discharge authorized → actual departure
  ADT-->>HK: BedVacated → cleaning task
  ED->>EDU: assign wound-care instructions (language), teach-back later
```

Burn fluid calculations remain **disabled** until a hospital-approved protocol version is registered in Edu3d with validation cases.

### 4.2 Recommended first implementation slice (Phase 2, lower risk)

**"OPD minor procedure with consumable"** — crosses all four rings without high-risk clinical logic:

1. **Adm1a** register patient (UHID, duplicate-candidate check) → open OPD encounter.
2. **Med2a** consultation note (signed version) + order "dressing procedure".
3. **Med2a** record procedure performed → consumes 1 dressing kit.
4. **Adm4d → Adm4c** stock issue with idempotency key (retry = no second deduction).
5. **Adm2a** charge from tariff version → **Adm2b** payment.
6. **Mnt3a** procedure-room cleaning task → verified.
7. **Edu4a/b** assign approved wound-care leaflet (English/Hindi) → print.
8. **Adm3d** audit trail viewable for the whole chain via correlation ID.

Demonstrates outbox, idempotency, audit, role checks, and the ring catalog end-to-end.

### 4.3 State machines (initial set)

```mermaid
stateDiagram-v2
  direction LR
  [*] --> occupied
  occupied --> discharge_initiated
  discharge_initiated --> occupied: cancelled
  discharge_initiated --> vacated_soiled: actual departure
  vacated_soiled --> cleaning_assigned
  cleaning_assigned --> cleaning_in_progress
  cleaning_in_progress --> inspection_pending
  inspection_pending --> cleaning_assigned: failed
  inspection_pending --> ready: verified
  ready --> occupied: allocation (locked)
  ready --> blocked
  blocked --> cleaning_assigned
```

Also defined for Phase 1–2: Task (`requested → accepted → in_progress → completed | failed | cancelled | compensated`), WorkOrder (Mnt1b list from spec), Charge (`captured → priced → posted → reversed`), ContentVersion (`draft → in_review → approved → retired`).

---

## 5. Permissions, governance, downtime, integrations

### 5.1 Permission model
- RBAC roles × attributes (`org, facility, department, care_relationship, shift, sensitivity, purpose`) evaluated **server-side** for every read, search, export, attachment, and subscription; default deny.
- Permissions are keyed to ring codes, e.g. `Adm4c:stock.issue`, `Med2a:note.sign`, `Mnt3a:cleaning.verify`.
- Break-glass (Adm3a): clinical roles only, reason required, 60-min default expiry, banner on every screen, mandatory post-event review queue.
- Electron UI hides unauthorised items but never renumbers the taxonomy.

### 5.2 Clinical-content governance (Edu3d registry)
Every calculator/score/checklist/alert has owner, source, licence, population, units, missing-data behaviour, version, approver, effective dates, worked examples. Unapproved content runs only in a watermarked demo mode. **No dose, coefficient, or threshold will be written by the developer** — slots exist, values come from approved institutional protocols.

### 5.3 Downtime policy (summary)
| Condition | Behaviour |
| --- | --- |
| Internet down, LAN up | Everything internal continues; external queues shown with counts |
| Workstation ↔ server lost | Red banner + last-sync time; writes disabled except drafts and code-timer local journal; never show unacknowledged saves as committed |
| Server/DB failover | Standby promoted by named authority; clients reconnect and re-verify pending idempotency keys |
| Recovery | Reconciliation queue for drafts, local code events, manual downtime forms |

### 5.4 Integration dependency inventory (all mocked & labelled until access exists)
OIDC IdP · ABDM sandbox (HIP/HIU, consent) · NHCX / PM-JAY / ESIC / CGHS / TPA · LIS analyzers (ASTM/HL7) · PACS + DICOM MWL · licensed drug-interaction DB · SNOMED CT / LOINC / ICD licences · SMS/WhatsApp/email gateway · video provider · BMS/telemetry gateways · GL/accounting system · biometric attendance.

---

## 6. Phased backlog and initial acceptance criteria

Full 64-row matrix: `docs/traceability-matrix.csv` (owner/dependency/evidence columns TBD).

| Phase | Subdivisions primarily touched | Exit evidence |
| --- | --- | --- |
| 0 Blueprint | all (spec) | This document, catalog validator passing |
| 1 Foundation | Adm3a, Adm3c, Adm3d, Adm4a | Packaged Electron shell, API + migrations, login, scope checks, audit, outbox, seeded catalog |
| 2 Connected release | Adm1a, Med2a, Adm4c/d, Adm2a/b, Mnt3a, Edu4a/b | §4.2 slice persisted end-to-end with retry + audit tests |
| 3 Inpatient & acute | Med1*, Med3a/b, Mnt1*, Edu3d | ED/IPD/OT/CSSD scenarios, downtime tests, clinical review |
| 4 Diagnostics & specialty | Med2b–d, Med3c/d, Med4*, Adm3b | Adapters tested against simulators |
| 5 Full operations | Mnt2–4, Mnt3b–d, Adm1b–d, Adm2c/d, Adm4b | Reconciled stock/finance, SLA workflows |
| 6 Education & research | Edu1*, Edu2*, Edu3a–c, Edu4c/d | Simulation isolation proven |
| 7 Pilot readiness | — | Restore drills, security assessment, signed sign-off |

**Phase 1–2 acceptance tests to automate first** (spec §17 numbers): #19 taxonomy (✅ validator exists), #1 no duplicate identity, #2 merge review only, #3 concurrent bed allocation, #8 no double stock/charge, #9 server-side authz incl. modified client requests, #10 break-glass, #15 no silent overwrite, #17 cross-facility denial.

---

## 7. Open questions (material only)

1. **Deployment ownership:** who runs the LAN server (hospital IT vs vendor) and which OS — affects packaging, backup and on-call.
2. **Existing systems:** is there a current HIS/LIS/PACS/accounting system to integrate or migrate from?
3. **Identity provider:** existing AD/Entra/Keycloak? Determines SSO/MFA route.
4. **"PLS" in Med1d:** which protocol family is meant (Paediatric Life Support per ERC/RC(UK), or something else)?
5. **Triage system:** ESI or MTS, and licence status.
6. **GL:** will MOHAN keep its own double-entry ledger or post to Tally/SAP/other?
7. **Clinical protocol owners** for burns, resuscitation, early warning scores, transfusion — needed before any calculator is enabled.
8. **Teaching status:** is the hospital NMC-recognised for residency (affects Edu1c scope)?

---

## 8. Feature-status register (as of this draft)

| Item | Status |
| --- | --- |
| Ring catalog + validator + traceability CSV | **Working** (run `node scripts/validate-taxonomy.mjs`) |
| Phase 1 foundation (Adm3a, Adm3c, Adm3d, Adm4a) | **Working, partial** — see `docs/01-phase1-foundation.md` |
| Everything else | **Planned** — specification only |
