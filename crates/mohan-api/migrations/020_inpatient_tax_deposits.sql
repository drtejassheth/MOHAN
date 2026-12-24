-- Discharge summary, the nursing chart (medicines given, intake and output), tax on bills, and deposits.

-- One discharge summary per visit. Dates, ward, tests and medicines are read from the visit when it is opened;
-- the doctor adds only the story of the stay and the advice.
CREATE TABLE discharge_summary (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  visit_id      uuid NOT NULL UNIQUE REFERENCES patient_visit(id),
  patient_id    uuid NOT NULL REFERENCES patient(id),
  summary_no    text,
  outcome       text NOT NULL DEFAULT 'discharged' CHECK (outcome IN ('discharged','against_advice','referred','died','absconded')),
  diagnosis     text,
  course        text,
  procedures    text,
  results       text,
  condition_end text,
  medicines     text,
  advice        text,
  follow_up     text,
  status        text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','final')),
  written_by    uuid NOT NULL REFERENCES app_user(id),
  written_at    timestamptz NOT NULL DEFAULT now(),
  updated_by    uuid REFERENCES app_user(id),
  updated_at    timestamptz NOT NULL DEFAULT now(),
  finalised_by  uuid REFERENCES app_user(id),
  finalised_at  timestamptz,
  amend_reason  text,
  version       int NOT NULL DEFAULT 1,
  CHECK ((status = 'final') = (finalised_at IS NOT NULL))
);
CREATE INDEX discharge_summary_patient_idx ON discharge_summary(patient_id);

-- Medicines given on the ward: each dose given, held back or refused, with who and when.
CREATE TABLE med_administration (
  id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id     uuid NOT NULL REFERENCES facility(id),
  visit_id        uuid NOT NULL REFERENCES patient_visit(id),
  patient_id      uuid NOT NULL REFERENCES patient(id),
  prescription_id uuid REFERENCES prescription(id),
  line            int,
  medicine        text NOT NULL,
  dose            text,
  outcome         text NOT NULL CHECK (outcome IN ('given','held','refused')),
  reason          text,
  at              timestamptz NOT NULL DEFAULT now(),
  by_user         uuid NOT NULL REFERENCES app_user(id),
  recorded_at     timestamptz NOT NULL DEFAULT now(),
  void_reason     text,
  voided_by       uuid REFERENCES app_user(id),
  voided_at       timestamptz,
  CHECK (outcome = 'given' OR reason IS NOT NULL)
);
CREATE INDEX med_administration_visit_idx ON med_administration(visit_id, at);

-- Intake and output: every amount taken in or passed out, in millilitres.
CREATE TABLE intake_output (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  visit_id    uuid NOT NULL REFERENCES patient_visit(id),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  direction   text NOT NULL CHECK (direction IN ('in','out')),
  kind        text NOT NULL,
  volume_ml   int NOT NULL CHECK (volume_ml BETWEEN 1 AND 5000),
  note        text,
  at          timestamptz NOT NULL DEFAULT now(),
  by_user     uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now(),
  void_reason text,
  voided_by   uuid REFERENCES app_user(id),
  voided_at   timestamptz
);
CREATE INDEX intake_output_visit_idx ON intake_output(visit_id, at);

-- Tax (GST). Most treatment is exempt, so the rate is 0 unless the hospital sets one on a service.
-- A line's tax is charged on its amount after discount.
ALTER TABLE billable_service ADD COLUMN tax_pct numeric(5,2) NOT NULL DEFAULT 0 CHECK (tax_pct BETWEEN 0 AND 40);
ALTER TABLE bill_line ADD COLUMN tax_pct numeric(5,2) NOT NULL DEFAULT 0 CHECK (tax_pct BETWEEN 0 AND 40);

-- Deposits (advances): money taken before the bill is ready, later used to pay bills or returned.
-- A positive amount was taken from the patient; a negative amount was given back.
CREATE TABLE patient_deposit (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id  uuid NOT NULL REFERENCES facility(id),
  patient_id   uuid NOT NULL REFERENCES patient(id),
  receipt_no   text NOT NULL,
  amount_paise int NOT NULL CHECK (amount_paise <> 0),
  mode         text NOT NULL CHECK (mode IN ('cash','upi','card','refund')),
  reference    text,
  note         text,
  taken_by     uuid NOT NULL REFERENCES app_user(id),
  taken_at     timestamptz NOT NULL DEFAULT now(),
  CHECK ((mode = 'refund') = (amount_paise < 0)),
  UNIQUE (facility_id, receipt_no)
);
CREATE INDEX patient_deposit_patient_idx ON patient_deposit(patient_id);

-- A bill can be paid from the patient's deposit.
ALTER TABLE payment DROP CONSTRAINT payment_mode_check;
ALTER TABLE payment ADD CONSTRAINT payment_mode_check CHECK (mode IN ('cash','upi','card','insurance','refund','deposit'));
