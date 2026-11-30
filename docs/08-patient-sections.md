# Patients in every Medical section

**Asked for (2026-11-30):** in New Arrival, step 2 chooses the department — Emergency, Outpatients,
Inpatients, Diagnostics — and then its section (Outpatients → OPD, Occupational Health, Infection Control,
Telemedicine, and so on). The patient then appears in that section, and can be sent to any other section.

## How it works

Each patient has one current **placement** (`patient_visit`): the Medical section (Med1a–Med4d) they are in,
with every move kept (`patient_visit_move`).

| Registered to / sent to | What happens |
| --- | --- |
| An **Emergency** section (ED Board, Trauma, Burns, Cardiac Arrest) | An ED episode is opened as before: triage, medico-legal flag, code clock. The section sets the presentation (Trauma → trauma, …). |
| Any **other** section | The patient is placed on that section's patient list. No triage. |
| Emergency → Emergency (e.g. ED Board → Trauma) | The section changes; the episode's presentation follows. |
| Outside → Emergency | An ED episode is opened. |
| Emergency → outside (e.g. → Wards) | Only after the doctor's disposition. The move is the patient's departure from the ED (bay cleaning requested). |
| Any move | The receiving section gets a task: "Patient sent to you: … from …". |

Patients leave a non-emergency section with **Discharge**; Emergency patients leave through the Disposition tab
(decision, then Departed).

**Who can:** registering needs the usual arrival permission; seeing a section's list needs that section's queue
view; sending on or discharging needs work access to the section the patient is in now.

## Screens

- **New Arrival:** department row, then that department's sections. Emergency shows vitals and triage;
  other departments do not. "+ Arrival" on a section's page pre-selects that section.
- **Emergency sections:** ED Board lists the whole department (with a Section column); Trauma, Burns and
  Cardiac Arrest list their own patients.
- **Other Medical sections:** a Patients list with Send to and Discharge.
- **Patient page (Emergency):** the current section and Send to, next to the care steps.

## Code

`migrations/006_patient_placement.sql`, `modules/visits.rs` (`/v1/units/{code}/patients`,
`/v1/visits/{id}/move`, `/v1/visits/{id}/close`), `/v1/arrivals` (any section), desktop `placement.rs`.
Tests: `tests/placement.rs`.
