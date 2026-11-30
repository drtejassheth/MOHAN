-- Billing and payments (features modelled on the OpenMRS billing module). Amounts are whole paise.

-- Services with a price. auto_unit_code: charged automatically when a visit starts in that section
-- (e.g. the OPD consultation fee) — entered once at arrival, billed without a second step.
CREATE TABLE billable_service (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id    uuid NOT NULL REFERENCES facility(id),
  code           text NOT NULL CHECK (code ~ '^[A-Z0-9][A-Z0-9-]{1,31}$'),
  name           text NOT NULL,
  category       text NOT NULL,
  price_paise    int NOT NULL CHECK (price_paise >= 0),
  auto_unit_code text REFERENCES ring_subdivision(code),
  active         boolean NOT NULL DEFAULT true,
  UNIQUE (facility_id, code)
);

CREATE TABLE bill (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  bill_no     text NOT NULL,
  patient_id  uuid NOT NULL REFERENCES patient(id),
  visit_id    uuid REFERENCES patient_visit(id),
  status      text NOT NULL DEFAULT 'open' CHECK (status IN ('open','final','void')),
  payer       text NOT NULL DEFAULT 'self' CHECK (payer IN ('self','insurance','scheme','free')),
  payer_ref   text,
  created_at  timestamptz NOT NULL DEFAULT now(),
  finalized_at timestamptz,
  void_reason text,
  version     int NOT NULL DEFAULT 1,
  UNIQUE (facility_id, bill_no)
);
CREATE UNIQUE INDEX bill_one_open_per_patient ON bill(facility_id, patient_id) WHERE status = 'open';

CREATE TABLE bill_line (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  bill_id     uuid NOT NULL REFERENCES bill(id),
  source      text NOT NULL CHECK (source IN ('service','order','dispense','manual')),
  ref_id      text,
  description text NOT NULL,
  qty         numeric(10,2) NOT NULL CHECK (qty > 0),
  unit_paise  int NOT NULL CHECK (unit_paise >= 0),
  discount_paise int NOT NULL DEFAULT 0 CHECK (discount_paise >= 0),
  discount_reason text,
  added_by    uuid NOT NULL REFERENCES app_user(id),
  added_at    timestamptz NOT NULL DEFAULT now(),
  removed_at  timestamptz,
  removed_reason text
);
CREATE INDEX bill_line_bill_idx ON bill_line(bill_id);

CREATE TABLE payment (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  bill_id      uuid NOT NULL REFERENCES bill(id),
  receipt_no   text NOT NULL,
  amount_paise int NOT NULL CHECK (amount_paise <> 0),
  mode         text NOT NULL CHECK (mode IN ('cash','upi','card','insurance','refund')),
  reference    text,
  taken_by     uuid NOT NULL REFERENCES app_user(id),
  taken_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX payment_bill_idx ON payment(bill_id);
