# Med2a — records shared by patients from RADHA

Patients who use the **RADHA** app keep their lab reports, a patient profile and a clinical record (history,
complications, examination) on their own computer. With one click RADHA makes an encrypted `.radha` file and
shows a 12-character **share code**. The patient sends the file (WhatsApp, email, AirDrop) and tells the doctor
the code separately.

## In MOHAN

**Medical › Outpatients › OPD → Records shared by patients (RADHA)**

1. **Open .radha file…**, type the share code, **Open**. The record opens.
2. Review it in four tabs:
   - **Reports** — every result as printed and in standard units, its reference range and status, RADHA's
     calculators, observations and the patient's questions, and the original report text. The doctor can correct
     a value or unit, untick a result, and write **Doctor's notes** for the report.
   - **Profile & clinical record** — height, weight, BP, conditions, medicines, allergies, family history, and the
     clinical record by section. Each value read from a document shows the document, date and page it came from.
   - **Documents** — clinical documents without lab tests (for example a case record).
   - **Changes** — every saved change: who, when, the note, and each value before and after.
3. **Save changes** (with an optional note for the patient). Saving is refused if someone else saved in between.
4. **Send back to patient…** makes a new encrypted `.radha` file with a **new code**; save it, send it to the
   patient and tell them the code. In RADHA they choose **Patients → Import shared file**, see every change, and
   accept it.

A record is marked **PATIENT-SHARED**: it comes from the patient and has not been verified by the hospital.

## Permissions (Med2a)

| Code | Granted to |
| --- | --- |
| `Med2a:radha.import` — import a `.radha` file | doctor |
| `Med2a:radha.read` — view imported records | doctor |
| `Med2a:radha.edit` — correct records and send a file back | doctor |

Every import, view, change and export is written to the audit trail (`radha.import`, `radha.read`,
`radha.edit`, `radha.export`).

## API

| Method | Path | |
| --- | --- | --- |
| POST | `/v1/radha/import` | `{ file, code, fileName? }` → `{ id, alreadyImported }`. The same file twice returns the same record. Up to 16 MB. |
| GET | `/v1/radha/records` | List for this facility. |
| GET | `/v1/radha/records/{id}` | Record with its payload and `version`. |
| POST | `/v1/radha/records/{id}/edits` | `{ version, edits: [{ path, value }], note? }` — JSON-pointer paths, limited to the profile, clinical record, conditions, result values/units/inclusion and report notes. Returns the new `version`; `409` if `version` is stale. |
| POST | `/v1/radha/records/{id}/export` | `{ fileName, file, code, shareId }` — a new encrypted file for the patient. |

When a corrected value is in the result's standard unit, MOHAN updates its standard value and low/normal/high
status; otherwise it marks the status for RADHA to re-check (RADHA re-derives every imported value from the
printed value and unit).

## File format

`.radha` version 1 — scrypt (N = 2¹⁵, r = 8, p = 1) derives a key from the code; AES-256-GCM encrypts the gzipped
JSON payload. Reader and writer: `crates/mohan-api/src/radha_share.rs`. Full specification: RADHA's
`docs/share-format.md`. The test fixture `crates/mohan-api/tests/fixtures/radha-demo.radha` is a real file made
by RADHA for its synthetic demo patient.

## Not yet

- Linking an imported record to a registered MOHAN patient (the `patient_id` column is ready).
- Merging a newer file from the same patient into an existing record (each file is imported as its own record).
