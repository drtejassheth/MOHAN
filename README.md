# MOHAN — Multi-Operative Hospital Administration Network

Connected hospital operations platform organised as four process rings (Medical, Maintenance,
Administration, Education) × 4 divisions × 4 subdivisions (a–d).

> **Status: development build** — one-step arrival, emergency (triage board, trauma & MTP, burns, ACLS code
> runner), queues and appointments, wards, patient chart, lab and radiology orders, pharmacy, stores, billing,
> theatre, forms, staff roster, reports and FHIR export, arranged as a patient journey. Synthetic data only;
> protocols await clinical-governance approval. Written entirely in **Rust**
> (see [docs/03-rust-rewrite.md](docs/03-rust-rewrite.md)).

![MOHAN: My work page with the menu arranged as the patient's visit, 1 Arrive to 8 Discharge](site/screens/my-work.jpg)

## Install

**[Download the latest version](https://github.com/drtejassheth/MOHAN/releases/latest)** — a Windows
installer (`…-windows-setup.exe`) and a Mac disk image (`…-mac.dmg`, Apple Silicon and Intel). The installed
app starts its own server and database and can **update itself automatically**: the Windows installer asks,
the Mac app asks the first time it opens, and **IT and audit › Updates** changes it later. The installers
are not code-signed yet, so Windows and macOS ask you to confirm the first time. Details:
[docs/12-installers-and-updates.md](docs/12-installers-and-updates.md).

## Layout

| Path | What |
| --- | --- |
| `taxonomy/catalog.json` | The fixed 4×4×4 ring catalog (single source of truth) |
| `crates/mohan-core` | Shared domain: catalog, permission codes, request schemas, task state machine, clinical rules (triage, GCS, shock, burns TBSA/fluids/sepsis, ACLS prompts, checklists, protocol registry), HR rules (leave days, attendance, pay, tax), patient records (sound-alike names, UHID check digit, vital and lab ranges), `validate-taxonomy` tool |
| `crates/mohan-api` | API server (axum + PostgreSQL): migrations, hash-chained audit, outbox, idempotency, authz, and the modules for arrival, emergency, patients, queues, wards, chart, orders, pharmacy, stock, billing, theatre, forms, staff, HR and payroll, reports and FHIR |
| `crates/mohan-desktop` | Desktop and browser client (Dioxus): the journey menu, My work, patient page with journey bar, every step's screens |
| `scripts/build-space.sh` | Builds the browser version for the Hugging Face Space |
| `packaging/`, `scripts/package-mac.sh`, `.github/workflows/installers.yml` | Windows and Mac installers, the update feed, and the GitHub workflow that builds, tries and publishes them |
| `site/` | Showcase website (`index.html`) and the app's process map (`sequence.html`) |
| `docs/` | Phase reports, feature write-ups, traceability matrix |

## How the app is arranged

The side menu follows the patient's visit: **1 Arrive → 2 Emergency → 3 Queue and consult → 4 Tests →
5 Pharmacy → 6 Ward and theatre → 7 Billing → 8 Discharge**, then the hospital's support areas (Stores, Staff,
IT, Reports, Forms) and the four-ring **Departments** catalogue. Each role opens on its own step, and every
patient page shows where the patient is and what is waiting. Details: [docs/11-journey-menu.md](docs/11-journey-menu.md).

### Screens

<table>
<tr><td width="50%" valign="top"><img src="site/screens/arrive-form.jpg" alt="1 Arrive: enter once, see what will happen before saving"><br><sub>1 Arrive: enter once, see what will happen before saving</sub></td><td width="50%" valign="top"><img src="site/screens/er-registered.jpg" alt="2 Emergency: registered, triaged and placed in one step"><br><sub>2 Emergency: registered, triaged and placed in one step</sub></td></tr>
<tr><td width="50%" valign="top"><img src="site/screens/consult-queue.jpg" alt="3 Queue and consult: tokens, priority and rooms"><br><sub>3 Queue and consult: tokens, priority and rooms</sub></td><td width="50%" valign="top"><img src="site/screens/patient-journey.jpg" alt="Patient page: the journey bar shows what is waiting"><br><sub>Patient page: the journey bar shows what is waiting</sub></td></tr>
<tr><td width="50%" valign="top"><img src="site/screens/tests-lab.jpg" alt="4 Tests: results flagged as they are typed"><br><sub>4 Tests: results flagged as they are typed</sub></td><td width="50%" valign="top"><img src="site/screens/pharmacist-view.jpg" alt="5 Pharmacy, as the pharmacist sees it"><br><sub>5 Pharmacy, as the pharmacist sees it</sub></td></tr>
<tr><td width="50%" valign="top"><img src="site/screens/billing.jpg" alt="7 Billing: fee, tests and medicines already on the bill"><br><sub>7 Billing: fee, tests and medicines already on the bill</sub></td><td width="50%" valign="top"><img src="site/screens/switch-user.jpg" alt="Switch user to see each role's view"><br><sub>Switch user to see each role's view</sub></td></tr>
</table>

Screens from the development build with synthetic patients.

## Registering a patient

Press **+ Arrival** (top bar) or open **1 Arrive** in the menu. Enter who the patient is, why they came and the first observations — once.
On **Register**, MOHAN registers the patient, records triage, places them in the right area, raises the
medico-legal and identification tasks, and for a cardiac arrest starts the code clock. The form shows what
will happen before anything is saved. Details: [docs/04-one-step-arrival.md](docs/04-one-step-arrival.md).

## Records shared by patients (RADHA)

Patients using the RADHA app can share their profile, clinical record and lab reports as an encrypted `.radha`
file with a share code. In **Medical › Outpatients › OPD**, open the file, review and correct it, add notes, and
send an updated file back. Details: [docs/06-radha-shared-records.md](docs/06-radha-shared-records.md).

## Patients

Find any patient from the top bar (name, UHID, ABHA number or phone), open their page to complete or correct
their details and confirm their identity, and see every visit with its moves between sections. A returning
patient gets a new visit, not a second record — the arrival form shows possible matches as you type.
**Find patient** lists everyone in the hospital now. Non-emergency sections run as **queues** (tokens,
priority, call to room, waiting-room screen); **Appointments** can be booked, checked in and tracked;
Inpatients sections have a **ward view** with beds and admission requests from the ED; **Lists** hold named
groups of patients. Patients can be registered to, listed in and sent
between any Medical section ([docs/08-patient-sections.md](docs/08-patient-sections.md)).

## Enter once, the rest follows

Features from the wider OpenMRS family are re-implemented in MOHAN's own code
([docs/09-openmrs-feature-plan.md](docs/09-openmrs-feature-plan.md),
[docs/10-openmrs-modules.md](docs/10-openmrs-modules.md)): the patient chart (vitals, allergies, problems,
notes, vaccines), lab and radiology orders with results, pharmacy and stores, billing, theatre, forms, staff
roster, reports and FHIR export. Each entry drives what comes after it: a section's visit fee, a test or a
dispensed medicine goes on the bill; critical vitals or results raise an urgent to-do; diagnoses join the
problem list; an appointment or a vaccine's next dose queues a reminder.

## Staff: HR and payroll

**Hospital → Staff** holds the whole staff side, with features re-implemented from Frappe HR in MOHAN's own
code: each person's record and history, leave, attendance with check-in, shifts, expense claims, advances and
travel, monthly payroll with payslips, hiring, appraisal, training and grievances. It follows the same rule:
the roster and approved leave fill the attendance sheet, the sheet and approved claims feed the pay run, an
accepted offer becomes the staff record, and a recorded last day leads to the final settlement. The pay rates
supplied are examples to be replaced. Details: [docs/13-staff-hr-payroll.md](docs/13-staff-hr-payroll.md).

## Website

`site/index.html` is a one-page tour of MOHAN (rings, the enter-once flow, features, screens, how to try it);
`site/sequence.html` maps the app's process sequence. Open either file in a browser.

## Use it in a browser (Hugging Face)

The full app also runs in a browser, with nothing to install: **[huggingface.co/spaces/drtejassheth/MOHAN](https://huggingface.co/spaces/drtejassheth/MOHAN)**
(private for now). The screens, MOHAN's server and its PostgreSQL database (PGlite) are compiled to WebAssembly,
so each browser keeps its own synthetic hospital and nothing is uploaded. Build it with
`sh scripts/build-space.sh OUT_DIR`; details in [docs/07-web-space.md](docs/07-web-space.md).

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

**No password while the app is being built.** The development server (embedded database, listening on this
computer only) lets the app open straight in as `master.demo` (all access). Click your name in the top bar to
view MOHAN as any other role — nurse, doctor, front office, auditor… — without a password. Roles,
permissions and the audit trail work exactly as with a password; sign-ins are recorded as `dev-open`.
Password-free sign-in is never offered with a real database or on a network address (`MOHAN_OPEN_ACCESS=0`
turns it off). See [docs/05-password-free-development.md](docs/05-password-free-development.md).

The password sign-in screen is kept for later. The synthetic dev accounts and their shared dev password are
defined in `crates/mohan-api/src/seed.rs`.

To use a real PostgreSQL server instead:

```bash
DATABASE_URL=postgres://mohan:***@db-host:5432/mohan MOHAN_SEED=1 cargo run --release -p mohan-api
```

## Verify

```bash
cargo test --workspace
```

Runs the catalog checks, the clinical-rule tests, the updater's checks, and 61 end-to-end API scenarios (each against its own
throw-away embedded PostgreSQL). Regenerate the traceability matrix with:

```bash
cargo run -p mohan-core --bin validate-taxonomy -- taxonomy/catalog.json --matrix docs/traceability-matrix.csv
```
