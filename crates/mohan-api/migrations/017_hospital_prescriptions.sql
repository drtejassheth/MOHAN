-- 017: the hospital's own details (entered once, printed on every page) and the prescription writer.

-- ---------------------------------------------------------------- hospital details
ALTER TABLE facility
  ADD COLUMN address         text,
  ADD COLUMN phone           text,
  ADD COLUMN email           text,
  ADD COLUMN website         text,
  ADD COLUMN tagline         text,
  ADD COLUMN registration_no text,      -- clinical establishment registration
  ADD COLUMN gstin           text,
  ADD COLUMN drug_licence_no text,
  ADD COLUMN timings         text,
  ADD COLUMN logo            text,      -- a small picture, kept as a data: URL
  ADD COLUMN rx_paper        text NOT NULL DEFAULT 'A4' CHECK (rx_paper IN ('A4','A5')),
  ADD COLUMN print_footer    text,
  ADD COLUMN updated_at      timestamptz,
  ADD COLUMN updated_by      uuid REFERENCES app_user(id);

-- ---------------------------------------------------------------- prescriptions
-- One page a doctor writes for a patient: diagnosis, medicines by composition (generic name), advice, tests and
-- follow-up. A draft belongs to the doctor writing it; issuing gives it a number and locks a copy of the
-- patient's, doctor's and hospital's details as printed. An issued prescription is never edited: it is cancelled
-- with a reason and written again.
CREATE TABLE prescription (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  rx_no         text,
  patient_id    uuid NOT NULL REFERENCES patient(id),
  visit_id      uuid REFERENCES patient_visit(id),
  unit_code     text REFERENCES ring_subdivision(code),
  status        text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','issued','cancelled')),
  rx_date       date NOT NULL DEFAULT current_date,
  vitals        jsonb NOT NULL DEFAULT '{}',
  complaints    text,
  findings      text,
  diagnosis     text,
  dx            jsonb NOT NULL DEFAULT '[]',   -- WHO ICD-11 codes picked: [{code, title}]
  meds          jsonb NOT NULL DEFAULT '[]',   -- [{composition, brand, form, dose, timing, food, n, unit, note}]
  advice        text,
  tests         text,
  follow_up     text,
  referral      text,
  printed       jsonb,                         -- patient, doctor and hospital as they stood when issued
  repeat_of     uuid REFERENCES prescription(id),
  doctor_id     uuid NOT NULL REFERENCES app_user(id),
  supply        text NOT NULL DEFAULT 'none' CHECK (supply IN ('none','waiting','done')),
  created_at    timestamptz NOT NULL DEFAULT now(),
  updated_at    timestamptz NOT NULL DEFAULT now(),
  issued_at     timestamptz,
  cancelled_at  timestamptz,
  cancelled_by  uuid REFERENCES app_user(id),
  cancel_reason text,
  version       int NOT NULL DEFAULT 1,
  UNIQUE (facility_id, rx_no),
  CHECK ((status = 'draft') = (rx_no IS NULL))
);
CREATE UNIQUE INDEX prescription_one_draft_idx ON prescription(patient_id, doctor_id) WHERE status = 'draft';
CREATE INDEX prescription_patient_idx ON prescription(patient_id, created_at DESC);
CREATE INDEX prescription_supply_idx ON prescription(facility_id, supply) WHERE supply = 'waiting';

-- What the pharmacy did with each medicine of an issued prescription: gave it from stock, or the patient buys it outside.
CREATE TABLE prescription_supply (
  prescription_id uuid NOT NULL REFERENCES prescription(id),
  line            int  NOT NULL CHECK (line BETWEEN 1 AND 40),
  outcome         text NOT NULL CHECK (outcome IN ('dispensed','outside')),
  item_id         uuid REFERENCES item(id),
  quantity        numeric(10,2) CHECK (quantity > 0),
  order_id        uuid REFERENCES clinical_order(id),
  done_by         uuid NOT NULL REFERENCES app_user(id),
  done_at         timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (prescription_id, line),
  CHECK ((outcome = 'dispensed') = (item_id IS NOT NULL AND quantity IS NOT NULL))
);

ALTER TABLE clinical_order ADD COLUMN prescription_id uuid REFERENCES prescription(id);

-- A doctor's own often-used medicines, offered first while typing.
CREATE TABLE rx_favourite (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  composition text NOT NULL,
  brand       text NOT NULL DEFAULT '',
  med         jsonb NOT NULL,
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX rx_favourite_one_idx ON rx_favourite(user_id, lower(composition), lower(brand));

-- Saved prescriptions to start from ("Viral fever", "Hypertension review"). A doctor's own, or shared with the hospital.
CREATE TABLE rx_template (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  name        text NOT NULL,
  shared      boolean NOT NULL DEFAULT false,
  body        jsonb NOT NULL,
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX rx_template_one_idx ON rx_template(user_id, lower(name));
