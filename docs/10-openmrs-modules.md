# Features from the wider OpenMRS family

**Source studied:** the active repositories of [github.com/openmrs](https://github.com/openmrs) (329 non-archived
repositories, 30 Nov 2026). They are MPL-2.0 licensed; MOHAN re-implements the *features* in its own Rust code
and data model. No code is copied.

## What came from where

| OpenMRS repository | In MOHAN | Where |
| --- | --- | --- |
| esm-patient-chart, emrapi | Vitals (with abnormal / critical flags, BMI), visit notes (SOAP), problem list, allergies, vaccinations, to-dos | Patient page → **Chart** |
| patientflags | Banner alerts: staff-raised (DNR, isolation, fall risk…) plus automatic (allergies, open MLC) | Patient banner |
| attachments, patientdocuments | Photos, scans, PDFs (≤ 4 MB, content checked against type) | Patient page → **Files** |
| esm-draw-app | Body map: click to mark wounds, burns, pain sites | Chart → Body map |
| medicationsideeffects | Drug-reaction reports; moderate or worse also become a drug allergy | Chart; Stock Issue list |
| tasks | Per-patient to-dos; critical results and pre-op checks create them automatically | Chart; each Medical section |
| chartsearchai, omnibar | **Find in chart** — word search across notes, results, problems, orders, forms, files (no AI) | Chart |
| esm-laboratory-app, labonfhir, bacteriology | Lab orders → collect (sample number + label) → results with reference ranges; critical value → urgent to-do | Patient → Orders; Diagnostics → **Laboratory** |
| radiology, radiologyapp | Imaging orders → book slot → findings / impression / PACS link | Diagnostics → **Radiology** |
| esm-dispensing-app, dispensing | Prescriptions (allergy check, quantity = dose × frequency × days), dispense or part-dispense | Stores → **Stock Issue** |
| esm-stock-management-app, stockmanagement | Batches with expiry, receive, count, issue to a section, write off, history; earliest expiry used first | Stores → **Stock**, **Stock Issue**, **Purchasing** (reorder list, CSV) |
| esm-billing-app, billing | Price list, automatic charges, discounts, payer (self / insurance / scheme / free), payments, receipts, day's collection | Finance → **Billing**, **Payments**; Patient → **Bills** |
| operationtheater | Theatre list per OT, booking without double-booking, start / finish / cancel | Inpatients → **Operation Theatre** |
| esm-form-builder, form-engine-lib | Design forms (text, number, choice, yes/no, date, headings), preview, publish, retire, versions | **Forms** page; Patient → **Forms** |
| esm-fast-data-entry-app | Quick back-entry of paper forms, patient after patient | Forms page; People → **Medical Records** |
| esm-patient-communications, smart-notifications | Reminders queued automatically (appointments, next vaccine dose); WhatsApp / SMS link, mark sent | People → **Front Office** |
| providermanagement | Staff credentials (council, registration, validity — expiring flagged), weekly duty roster | People → **Rosters** |
| esm-admin-tools, user-onboarding-app | Users and roles (add, give / remove roles, disable); first-use tour | IT → **Access**; Home |
| fhir2, clientregistry, smartonfhir | FHIR R4 bundle export of a patient (Patient, Encounter, Condition, AllergyIntolerance, Observation, DiagnosticReport, MedicationRequest, Immunization) | IT → **Integrations** |
| dhisconnector | Monthly figures as a DHIS2 data value set | IT → **Integrations** |
| reporting, report-builder, cohortbuilder | Hospital figures for a date range (CSV); **Find patients** by sex, age, problem, abnormal test, section, allergy, in hospital — saved as a patient list | **Reports** page |
| addresshierarchy | All states and UTs; PIN code suggests the state; districts learned from registrations | Patient → Details → Edit |
| namephonetics | Sound-alike search for Indian names (Sunita / Suneeta / Sunitha, Lakshmi / Laxmi) | Top-bar search |
| idgen | UHID with a Luhn check digit (`FAC-01-26-000123-7`); a mistyped UHID is reported as such | Registration; search |
| printer | Wristband (with barcode), sample label, bill / receipt | Patient banner, Laboratory, bills |

Already in MOHAN before this: patient-management (all five phases), queue / patientqueueing, bedmanagement,
appointmentscheduling, registrationcore, auditlog. Not brought over: OpenMRS's own platform plumbing (core, spa,
legacy UI, REST, event bus, sync), old form systems (htmlformentry, xforms), disease-specific programmes (mdrtb),
rule engines (MOHAN's clinical rules are in Rust).

## Enter once — what now happens automatically

- **Arrival** in a section charges that section's visit fee (OPD consultation, emergency registration, teleconsultation).
- **Ordering** a test or scan bills it; cancelling withdraws the charge.
- **Dispensing** takes stock earliest-expiry first and bills each unit; partial dispensing is tracked.
- **Critical vitals or results** create an urgent to-do for the patient's section.
- **Diagnoses in a note** are added to the problem list.
- **A moderate or worse drug reaction** becomes a drug allergy, which the next prescription is checked against.
- **Booking an operation** sends the ward a pre-op checklist to-do; **finishing** writes the procedure note and bills theatre charges.
- **Booking an appointment** (or recording a vaccine's next dose) queues a reminder for the day before; cancelling removes it.

## New roles (synthetic demo users)

| Role | Demo user | Can |
| --- | --- | --- |
| Laboratory technician | `lab.demo` | Lab work list (Med4a) |
| Radiographer / radiologist | `rad.demo` | Imaging work list (Med4b) |
| Pharmacist | `pharm.demo` | Dispensing, stock |
| Billing / cashier | `bill.demo` | Bills, prices, payments |

Existing roles gained: doctors — chart, orders, theatre, FHIR export; nurses — chart; front office — reminders;
storekeeper — stock; system administrator — users, staff, reports, integrations; clinical governance — forms,
reports; medical records — back-entry, FHIR export; auditor — reports.

## Data

Migrations 012–015. Seed (synthetic): 10 lab tests with reference ranges, 6 imaging studies, 7 services with
prices, 7 medicines with two stock batches each (one expiring within 45 days). Reference ranges and prices are
placeholders — a hospital must set its own before clinical use.

## Tests

`crates/mohan-api/tests/clinical.rs` covers the chart, sound-alike search and UHID check, orders and results,
allergy override, dispensing and stock, billing and payments, theatre, forms, reminders, reports, FHIR export,
staff and user administration. The whole workspace: 105 tests pass.
