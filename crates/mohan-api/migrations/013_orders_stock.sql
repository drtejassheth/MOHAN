-- Orders, results and pharmacy stock (features modelled on OpenMRS laboratory, radiology, dispensing and
-- stock management). MOHAN's own data model.

-- What can be ordered: lab tests (with result components and reference ranges) and imaging studies.
-- Medicines are ordered from the facility's item list (item_type 'drug').
CREATE TABLE order_concept (
  code        text PRIMARY KEY CHECK (code ~ '^[A-Z0-9][A-Z0-9-]{1,31}$'),
  kind        text NOT NULL CHECK (kind IN ('lab','imaging')),
  name        text NOT NULL,
  category    text NOT NULL,
  specimen    text,
  -- [{code, name, unit, low, high, critLow, critHigh, type: 'number'|'text'}]
  components  jsonb NOT NULL DEFAULT '[]',
  price_paise int NOT NULL DEFAULT 0 CHECK (price_paise >= 0),
  turnaround_min int,
  active      boolean NOT NULL DEFAULT true
);

ALTER TABLE item ADD COLUMN price_paise int CHECK (price_paise >= 0), ADD COLUMN strength text, ADD COLUMN form text;

CREATE TABLE clinical_order (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  order_no      text NOT NULL,
  patient_id    uuid NOT NULL REFERENCES patient(id),
  visit_id      uuid REFERENCES patient_visit(id),
  kind          text NOT NULL CHECK (kind IN ('lab','imaging','drug')),
  concept_code  text REFERENCES order_concept(code),
  item_id       uuid REFERENCES item(id),
  name          text NOT NULL,
  priority      text NOT NULL DEFAULT 'routine' CHECK (priority IN ('routine','urgent','stat')),
  status        text NOT NULL DEFAULT 'ordered' CHECK (status IN ('ordered','in_progress','completed','cancelled','declined')),
  instructions  text,
  -- medicines
  dose          numeric(10,3),
  dose_unit     text,
  route         text,
  frequency     text,
  duration_days int CHECK (duration_days BETWEEN 1 AND 365),
  quantity      numeric(10,2) CHECK (quantity > 0),
  dispensed_qty numeric(10,2) NOT NULL DEFAULT 0,
  allergy_override text,
  -- lab / imaging work
  sample_no     text,
  collected_at  timestamptz,
  collected_by  uuid REFERENCES app_user(id),
  scheduled_at  timestamptz,
  ordering_unit text REFERENCES ring_subdivision(code),
  ordered_by    uuid NOT NULL REFERENCES app_user(id),
  ordered_at    timestamptz NOT NULL DEFAULT now(),
  completed_by  uuid REFERENCES app_user(id),
  completed_at  timestamptz,
  stop_reason   text,
  version       int NOT NULL DEFAULT 1,
  CHECK ((kind = 'drug') = (item_id IS NOT NULL)),
  CHECK ((kind = 'drug') OR concept_code IS NOT NULL),
  UNIQUE (facility_id, order_no)
);
CREATE INDEX clinical_order_patient_idx ON clinical_order(patient_id, ordered_at DESC);
CREATE INDEX clinical_order_work_idx ON clinical_order(facility_id, kind, status);

CREATE TABLE lab_result (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  order_id       uuid NOT NULL REFERENCES clinical_order(id),
  component_code text NOT NULL,
  component_name text NOT NULL,
  value_num      numeric(14,4),
  value_text     text,
  unit           text,
  ref_range      text,
  flag           text NOT NULL DEFAULT 'normal' CHECK (flag IN ('normal','low','high','critical_low','critical_high','abnormal')),
  entered_by     uuid NOT NULL REFERENCES app_user(id),
  entered_at     timestamptz NOT NULL DEFAULT now(),
  CHECK (value_num IS NOT NULL OR value_text IS NOT NULL),
  UNIQUE (order_id, component_code)
);

CREATE TABLE imaging_report (
  order_id    uuid PRIMARY KEY REFERENCES clinical_order(id),
  findings    text NOT NULL,
  impression  text NOT NULL,
  image_url   text,
  reported_by uuid NOT NULL REFERENCES app_user(id),
  reported_at timestamptz NOT NULL DEFAULT now()
);

-- Stock by batch and expiry. Issues and dispensing take the earliest expiry first.
CREATE TABLE stock_batch (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  item_id     uuid NOT NULL REFERENCES item(id),
  batch_no    text NOT NULL,
  expiry_date date,
  qty         numeric(12,2) NOT NULL DEFAULT 0 CHECK (qty >= 0),
  unit_cost_paise int CHECK (unit_cost_paise >= 0),
  received_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (facility_id, item_id, batch_no)
);
CREATE INDEX stock_batch_item_idx ON stock_batch(facility_id, item_id);

CREATE TABLE stock_txn (
  id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  facility_id uuid NOT NULL REFERENCES facility(id),
  item_id     uuid NOT NULL REFERENCES item(id),
  batch_id    uuid NOT NULL REFERENCES stock_batch(id),
  kind        text NOT NULL CHECK (kind IN ('receipt','issue','dispense','adjust','expired','return')),
  qty         numeric(12,2) NOT NULL CHECK (qty <> 0),
  unit_code   text REFERENCES ring_subdivision(code),
  order_id    uuid REFERENCES clinical_order(id),
  supplier    text,
  reason      text,
  actor_id    uuid NOT NULL REFERENCES app_user(id),
  at          timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX stock_txn_item_idx ON stock_txn(facility_id, item_id, at DESC);
