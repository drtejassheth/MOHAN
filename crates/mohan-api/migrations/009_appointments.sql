-- Appointments (OpenMRS-style) for non-emergency Medical sections: booked → checked in (starts a visit)
-- → completed when the patient leaves; or cancelled with a reason. "Missed" = still booked after its day.
CREATE TABLE appointment (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  patient_id    uuid NOT NULL REFERENCES patient(id),
  unit_code     text NOT NULL REFERENCES ring_subdivision(code) CHECK (unit_code LIKE 'Med%' AND unit_code NOT LIKE 'Med1%'),
  provider_id   uuid REFERENCES app_user(id),
  starts_at     timestamptz NOT NULL,
  duration_min  int NOT NULL CHECK (duration_min BETWEEN 5 AND 240),
  status        text NOT NULL DEFAULT 'scheduled' CHECK (status IN ('scheduled','checked_in','completed','cancelled')),
  reason        text,
  cancel_reason text,
  visit_id      uuid REFERENCES patient_visit(id),
  created_by    uuid NOT NULL REFERENCES app_user(id),
  created_at    timestamptz NOT NULL DEFAULT now(),
  version       int NOT NULL DEFAULT 1,
  CHECK (status <> 'cancelled' OR cancel_reason IS NOT NULL),
  CHECK (status NOT IN ('checked_in','completed') OR visit_id IS NOT NULL)
);
CREATE INDEX appointment_day_idx ON appointment(facility_id, starts_at);
CREATE INDEX appointment_patient_idx ON appointment(patient_id);
