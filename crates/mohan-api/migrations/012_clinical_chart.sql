-- Patient chart (features modelled on OpenMRS patient chart, patient flags, attachments, tasks, draw app,
-- medication side effects and name phonetics). MOHAN's own data model.

-- Sound-alike keys for name search (filled by the server; see mohan_core::records::phonetic).
ALTER TABLE patient ADD COLUMN given_phonetic text, ADD COLUMN family_phonetic text;
CREATE INDEX patient_given_phonetic_idx ON patient(org_id, given_phonetic);
CREATE INDEX patient_family_phonetic_idx ON patient(org_id, family_phonetic);

CREATE TABLE vital_sign (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id  uuid NOT NULL REFERENCES facility(id),
  patient_id   uuid NOT NULL REFERENCES patient(id),
  visit_id     uuid REFERENCES patient_visit(id),
  taken_at     timestamptz NOT NULL DEFAULT now(),
  bp_systolic  int CHECK (bp_systolic BETWEEN 30 AND 300),
  bp_diastolic int CHECK (bp_diastolic BETWEEN 10 AND 200),
  pulse        int CHECK (pulse BETWEEN 10 AND 300),
  resp_rate    int CHECK (resp_rate BETWEEN 2 AND 80),
  temp_c       numeric(4,1) CHECK (temp_c BETWEEN 25 AND 45),
  spo2         int CHECK (spo2 BETWEEN 30 AND 100),
  weight_kg    numeric(6,2) CHECK (weight_kg > 0 AND weight_kg <= 400),
  height_cm    numeric(5,1) CHECK (height_cm BETWEEN 20 AND 260),
  pain         int CHECK (pain BETWEEN 0 AND 10),
  glucose_mgdl int CHECK (glucose_mgdl BETWEEN 10 AND 1500),
  note         text,
  recorded_by  uuid NOT NULL REFERENCES app_user(id),
  entered_in_error_at timestamptz
);
CREATE INDEX vital_sign_patient_idx ON vital_sign(patient_id, taken_at DESC);

CREATE TABLE allergy (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  allergen    text NOT NULL,
  kind        text NOT NULL CHECK (kind IN ('drug','food','environment','other')),
  reaction    text,
  severity    text NOT NULL CHECK (severity IN ('mild','moderate','severe')),
  status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX allergy_patient_idx ON allergy(patient_id);

-- Problem list (conditions / diagnoses).
CREATE TABLE condition (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  name        text NOT NULL,
  icd_code    text,
  onset_date  date,
  status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active','resolved')),
  resolved_at timestamptz,
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX condition_patient_idx ON condition(patient_id);

-- Visit / progress notes (SOAP).
CREATE TABLE clinical_note (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  visit_id    uuid REFERENCES patient_visit(id),
  unit_code   text REFERENCES ring_subdivision(code),
  kind        text NOT NULL DEFAULT 'visit' CHECK (kind IN ('visit','progress','procedure','discharge')),
  subjective  text,
  objective   text,
  assessment  text,
  plan        text,
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX clinical_note_patient_idx ON clinical_note(patient_id, recorded_at DESC);

CREATE TABLE immunization (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  vaccine     text NOT NULL,
  dose_no     int CHECK (dose_no BETWEEN 1 AND 10),
  given_on    date NOT NULL,
  batch_no    text,
  next_due    date,
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX immunization_patient_idx ON immunization(patient_id);

-- Alerts shown on the patient banner.
CREATE TABLE patient_flag (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  kind        text NOT NULL CHECK (kind IN ('dnr','isolation','fall_risk','violence_risk','vip','pregnant','other')),
  note        text,
  raised_by   uuid NOT NULL REFERENCES app_user(id),
  raised_at   timestamptz NOT NULL DEFAULT now(),
  cleared_by  uuid REFERENCES app_user(id),
  cleared_at  timestamptz
);
CREATE INDEX patient_flag_patient_idx ON patient_flag(patient_id) WHERE cleared_at IS NULL;

-- Per-patient clinical to-do list.
CREATE TABLE clinical_task (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  title       text NOT NULL,
  due_at      timestamptz,
  unit_code   text REFERENCES ring_subdivision(code),
  priority    text NOT NULL DEFAULT 'routine' CHECK (priority IN ('routine','urgent')),
  source      text NOT NULL DEFAULT 'manual' CHECK (source IN ('manual','critical_result','system')),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  done_by     uuid REFERENCES app_user(id),
  done_at     timestamptz
);
CREATE INDEX clinical_task_open_idx ON clinical_task(facility_id, patient_id) WHERE done_at IS NULL;

CREATE TABLE patient_attachment (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  file_name   text NOT NULL,
  mime_type   text NOT NULL,
  size_bytes  int NOT NULL CHECK (size_bytes > 0 AND size_bytes <= 4194304),
  data_base64 text NOT NULL,
  caption     text,
  uploaded_by uuid NOT NULL REFERENCES app_user(id),
  uploaded_at timestamptz NOT NULL DEFAULT now(),
  deleted_at  timestamptz
);
CREATE INDEX patient_attachment_patient_idx ON patient_attachment(patient_id) WHERE deleted_at IS NULL;

-- Marks on a body outline (wounds, burns, pain sites). x/y are percentages of the outline.
CREATE TABLE body_mark (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  view        text NOT NULL CHECK (view IN ('front','back')),
  x_pct       numeric(5,2) NOT NULL CHECK (x_pct BETWEEN 0 AND 100),
  y_pct       numeric(5,2) NOT NULL CHECK (y_pct BETWEEN 0 AND 100),
  label       text NOT NULL,
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now(),
  removed_at  timestamptz
);
CREATE INDEX body_mark_patient_idx ON body_mark(patient_id) WHERE removed_at IS NULL;

-- Adverse drug reactions (pharmacovigilance).
CREATE TABLE adverse_reaction (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  drug        text NOT NULL,
  reaction    text NOT NULL,
  severity    text NOT NULL CHECK (severity IN ('mild','moderate','severe','life_threatening')),
  onset_date  date,
  action      text NOT NULL CHECK (action IN ('none','dose_reduced','stopped','treated')),
  outcome     text NOT NULL DEFAULT 'unknown' CHECK (outcome IN ('recovered','recovering','not_recovered','fatal','unknown')),
  reported_by uuid NOT NULL REFERENCES app_user(id),
  reported_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adverse_reaction_facility_idx ON adverse_reaction(facility_id, reported_at DESC);
