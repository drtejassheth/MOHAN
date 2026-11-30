# Features from OpenMRS patient management — plan

**Source studied:** [openmrs/openmrs-esm-patient-management](https://github.com/openmrs/openmrs-esm-patient-management)
(commit e217014, 28 Nov 2026). It is MPL-2.0 licensed TypeScript/React; MOHAN re-implements the *features*
in its own Rust code and data model — no code is copied.

## Feature map

| OpenMRS module | What it does | MOHAN before | Where it goes in MOHAN | Phase |
| --- | --- | --- | --- | --- |
| Patient search | Find by name / ID / phone; open the patient | Missing — every arrival made a new provisional record | Top-bar search; Adm1a | **1** |
| Patient registration | Full demographics, address, identifiers, next of kin, edit later, duplicate warning | Provisional registration only | Patient page (Adm1a), arrival form | **1** |
| Active visits | Who is in the hospital now; visit detail | Section lists only | Active Visits page | **1** |
| Service queues | Per-service queue: waiting → in service → finished, priority, call patient, token screen, wait-time metrics | Missing | OPD and other section lists become queues | **2 — done** |
| Appointments | Book by service/provider/date, calendar, check-in, missed / cancelled, workload | Missing | Appointments page; check-in starts a visit | **3 — done** |
| Ward app | Ward view of inpatients, admission requests (from ED "admit"), admit, transfer, discharge, ward notes | Missing | Inpatients sections (Med3a–d) | **4 — done** |
| Bed management | Bed types, tags, beds per ward with layout, occupancy | Missing | Bed Set-up page | **4 — done** |
| Patient lists | User-made lists of patients (add / remove) | Missing | Lists page + patient page | **5 — done** |
| Home dashboard | Configurable dashboard | MOHAN Home already covers it | — | — |

## Phase 1 — done in this change

- **Patient search** (top bar): by name, alias, UHID, ABHA number or phone; shows where the patient is now.
- **Patient page:** details with **Edit** — names, sex, date of birth or age, phone, address (house/street,
  village/city, district, state, PIN), ABHA number, another ID, next of kin — and **Identity confirmed**,
  which removes the provisional mark. Visit history with every move between sections.
- **Returning patients:** the arrival form shows possible matches while the name or phone is typed;
  **Use** registers the arrival for that existing patient instead of creating a duplicate. "New visit" on the
  patient page does the same.
- **Active Visits:** everyone currently placed in a Medical section, by department.
- Permissions: `Adm1a:patient.read` (find and view; front office, nurses, doctors, records) and
  `Adm1a:patient.edit` (edit and confirm identity; front office, records). Searches and record views are
  audited (without the search text).

## Phase 2 — service queues (done)

Every non-emergency section's patient list is a queue: a **token** per section per day (restarts daily, India
time), **priority** (emergency / urgent / routine — sorts the queue), **Call** to a room (waiting → with room),
**Back** to waiting, and figures: waiting, in service, seen today, average wait. **Screen** opens a waiting-room
display with token numbers and rooms only — no names. Sending a patient on gives them a new token in the new
section. Emergency sections keep triage order on the ED board.

## Phase 3 — appointments (done)

**Appointments** page: day list with figures (booked, checked in, done, missed, cancelled), month calendar,
section filter. **Book** (patient search, section, optional doctor, time, length, reason) — refused if the
doctor or the patient is already booked then, in the past, or in an Emergency section. **Move**, **Cancel**
(reason required), **Check in** on the day → the patient's visit starts in that section's queue; the
appointment is **completed** when the patient is discharged. A booking still open after its day shows as
**missed**. Also listed on the patient page with **+ Book**. Permission `Adm1a:appointment.manage`
(front office, doctors); everyone who can find patients can view.

## Phase 4 — wards and beds (done)

- ED **Disposition → Admit** now asks **Admit to** (an Inpatients section) and creates an **admission
  request** on that ward.
- The **ward view** (Inpatients sections): admission requests (**Admit** into a chosen bed or none,
  **Decline**), the **bed layout** by row/column with occupant, time, reason and last note, patients **without a
  bed**, and per patient: move to another free bed, **Note**, **Send to**, **Discharge** (frees the bed).
  Admitting moves the patient out of the ED (departure, bay cleaning) and into the ward.
- **Bed Set-up** (`Med3a:bed.configure`, administrator): add beds (section, label, type, tags, row, column),
  retire / restore (not while occupied), add bed types. Synthetic beds: Wards W-01…W-08, Maternity M-01…M-04.

## Phase 5 — patient lists (done)

**Lists** page: create named lists (with description), open a list to see each patient and **where they are
now**, add patients by search, remove them; only the list's maker renames or deletes it. The patient page shows
the lists a patient is on and **Add to list**.
