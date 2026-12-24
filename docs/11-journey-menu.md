# Journey menu — the app arranged in visit order

**Decision (11 Dec 2026):** option A from the process-sequence map (`site/sequence.html`). The screens are
reached in the order a patient's visit happens, instead of by ring and department. Nothing was removed and the
server is unchanged (one field added to Active Visits); only where each screen is reached from changed.

## The side menu

| Group | Items |
| --- | --- |
| — | **My work** (home), **Find patient**, **Lists** |
| Journey | **1 Arrive**, **2 Emergency**, **3 Queue and consult**, **4 Tests**, **5 Pharmacy**, **6 Ward and theatre**, **7 Billing**, **8 Discharge** |
| Hospital | **Stores**, **Staff**, **IT and audit**, **Reports**, **Forms**, **Departments** |

Each user sees only the steps and areas they can work in (from their permissions). A step strip (1–8) runs
across the top of every step page and of My work.

## What each step holds

| Step | Tabs | Was under |
| --- | --- | --- |
| 1 Arrive | New arrival · Appointments | top-bar Arrival; Appointments page |
| 2 Emergency | ED Board · Trauma · Burns · Cardiac Arrest | Medical › Emergency |
| 3 Queue and consult | OPD · Occupational Health · Infection Control · Telemedicine (queue + to-dos; RADHA records in OPD) | Medical › Outpatients |
| 4 Tests | Laboratory · Radiology (work lists; walk-in queue folded below) · Blood Bank · Nutrition | Medical › Diagnostics |
| 5 Pharmacy | Prescriptions · Reactions | Administration › Stores › Stock Issue |
| 6 Ward and theatre | Wards · Operation Theatre · Maternity · Day Care | Medical › Inpatients |
| 7 Billing | Bills · Payments · Prices · Insurance · Accounts | Administration › Finance |
| 8 Discharge | Ready to leave (discharge, or Disposition for emergency patients; Follow-up booking) · Reminders | queue rows, ward beds, Administration › People › Front Office |

Hospital areas: **Stores** (Stock, Purchasing, Issue, Item list), **Staff** (people, roster, leave, attendance, claims, payroll,
hiring, appraisal, training — see `13-staff-hr-payroll.md`), **IT and audit** (Hospital, Access,
Integrations, IT support, Audit, Licences; Backup and Updates in the installed app). **Departments** keeps the four-ring catalogue (including Maintenance and
Education); a section that is worked in the journey opens its step or area.

## Patient page

A step bar under the banner shows the visit: done steps ticked, the current step highlighted, and what is
waiting (tests, medicines to give, the bill due). The **Now** button opens the chart (or the emergency record),
**Waiting** buttons open the work list or bill that is holding the patient, and **Then: Discharge** closes the
visit. With no active visit it offers **1 Arrive: new visit**.

Tabs: Details · Chart · Orders · Prescription · Nursing (a ward or emergency stay) · Papers (discharge summary,
certificates, consents) · Forms · Files · Bills (with the deposit). See `14-prescriptions-and-printing.md`
and `16-registers-and-inpatient.md`.

## Fewer duplicates

- **One Discharge:** step 8 and the patient page. Removed from every queue row and ward bed.
- **One Arrival:** the top-bar button and step 1. Removed from section queues.
- **Forms:** the Forms page (design and quick entry) and the patient's Forms tab; no longer also under Medical Records.
- Lab and Radiology tabs lead with their work list; patients sent straight to the section are folded under it.
- Step pages show no generic Tasks card (still on the Departments catalogue). No section is "Coming soon" any more:
  each has its own screens or its registers.

## Opening step by role

| Role | Opens on |
| --- | --- |
| Front office | 1 Arrive |
| Doctor, nurse | 3 Queue and consult |
| Lab technician / radiographer / blood bank | 4 Tests (Laboratory / Radiology / Blood Bank) |
| Pharmacist | 5 Pharmacy |
| Cashier | 7 Billing › Payments |
| Storekeeper | Stores; system administrator: IT and audit; auditor: Reports; clinical governance: Forms |
| Insurance desk | 7 Billing › Insurance |
| Dietitian | 4 Tests › Nutrition |
| Maintenance, quality officer, educator | their own section in Departments (its registers) |
| Owner of a real hospital | My work |
| Several roles, or the development master | My work |

## Code

`crates/mohan-desktop/src/journey.rs` (steps, areas, tabs, opening route, step bar); `app.rs` (menu, routes;
old addresses such as a department section or the Arrival route are redirected in `Ctx::go`).
