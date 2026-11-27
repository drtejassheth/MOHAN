-- Med2a: patient-held records shared from the RADHA app (.radha files, format version 1).
-- The patient sends an encrypted file and tells the doctor its code; MOHAN keeps the decrypted
-- profile and reports so the doctor can review and correct them, then send a new file back.
CREATE TABLE radha_record (
  id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id            uuid NOT NULL REFERENCES organization(id),
  facility_id       uuid NOT NULL REFERENCES facility(id),
  patient_id        uuid REFERENCES patient(id),          -- optional link to a MOHAN patient
  share_id          text NOT NULL,                         -- shareId of the file that was imported
  radha_patient_id  text,                                  -- RADHA's id for the patient (matches later files)
  source_app        text NOT NULL,
  source_version    text,
  source_role       text NOT NULL CHECK (source_role IN ('patient','doctor')),
  file_name         text,
  patient_name      text,
  patient_sex       text,
  patient_dob       text,
  report_count      int NOT NULL DEFAULT 0,
  payload           jsonb NOT NULL,                        -- the decrypted payload, edited in place
  version           int NOT NULL DEFAULT 1,
  imported_by       uuid NOT NULL REFERENCES app_user(id),
  imported_at       timestamptz NOT NULL DEFAULT now(),
  updated_by        uuid REFERENCES app_user(id),
  updated_at        timestamptz,
  UNIQUE (facility_id, share_id)
);
CREATE INDEX radha_record_patient_idx ON radha_record(facility_id, lower(patient_name));
CREATE INDEX radha_record_radha_patient_idx ON radha_record(facility_id, radha_patient_id);
