-- Where each patient is now: one active placement per patient, in one Medical-ring section (Med1a–Med4d),
-- with every move kept. Emergency placements are tied to the ED episode; other sections hold the patient
-- directly until a section-specific module exists.
CREATE TABLE patient_visit (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id    uuid NOT NULL REFERENCES facility(id),
  patient_id     uuid NOT NULL REFERENCES patient(id),
  unit_code      text NOT NULL REFERENCES ring_subdivision(code) CHECK (unit_code LIKE 'Med%'),
  reason         text NOT NULL,
  arrival_mode   text NOT NULL,
  arrived_at     timestamptz NOT NULL,
  unit_since     timestamptz NOT NULL DEFAULT now(),
  weight_kg      numeric(6,2) CHECK (weight_kg > 0 AND weight_kg <= 400),
  ed_episode_id  uuid REFERENCES ed_episode(id),
  status         text NOT NULL DEFAULT 'active' CHECK (status IN ('active','closed')),
  closed_at      timestamptz,
  close_reason   text,
  created_by     uuid NOT NULL REFERENCES app_user(id),
  version        int NOT NULL DEFAULT 1,
  CHECK ((status = 'closed') = (closed_at IS NOT NULL))
);
CREATE UNIQUE INDEX patient_visit_one_active ON patient_visit(patient_id) WHERE status = 'active';
CREATE INDEX patient_visit_unit_idx ON patient_visit(facility_id, unit_code) WHERE status = 'active';
CREATE INDEX patient_visit_episode_idx ON patient_visit(ed_episode_id);

CREATE TABLE patient_visit_move (
  id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  visit_id   uuid NOT NULL REFERENCES patient_visit(id),
  from_unit  text,
  to_unit    text NOT NULL,
  reason     text,
  actor_id   uuid NOT NULL REFERENCES app_user(id),
  at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX patient_visit_move_idx ON patient_visit_move(visit_id);

-- Cross-ring tasks may now be about a placement (e.g. "patient sent to you").
ALTER TABLE task DROP CONSTRAINT IF EXISTS task_subject_type_check;
ALTER TABLE task ADD CONSTRAINT task_subject_type_check CHECK (subject_type IN ('ed_episode','code_session','patient_visit'));

-- The emergency movement log also records changes of section (e.g. ED board → Trauma).
ALTER TABLE ed_movement DROP CONSTRAINT IF EXISTS ed_movement_field_check;
ALTER TABLE ed_movement ADD CONSTRAINT ed_movement_field_check CHECK (field IN ('area','status','doctor','disposition','section'));

-- Patients already in the emergency department are placed in the section matching their presentation.
INSERT INTO patient_visit (facility_id, patient_id, unit_code, reason, arrival_mode, arrived_at, unit_since, weight_kg, ed_episode_id, created_by)
SELECT e.facility_id, e.patient_id,
       CASE e.presentation WHEN 'trauma' THEN 'Med1b' WHEN 'burn' THEN 'Med1c' WHEN 'cardiac_arrest' THEN 'Med1d' ELSE 'Med1a' END,
       e.complaint, e.arrival_mode, e.arrival_at, e.arrival_at, e.weight_kg, e.id, e.created_by
  FROM ed_episode e
 WHERE e.status <> 'departed';
INSERT INTO patient_visit_move (visit_id, from_unit, to_unit, reason, actor_id, at)
SELECT v.id, NULL, v.unit_code, 'Registered', v.created_by, v.arrived_at FROM patient_visit v;
