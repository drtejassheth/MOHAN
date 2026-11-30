-- Wards and beds (OpenMRS ward app + bed management): bed types, beds per section with layout and tags,
-- who is in which bed, admission requests (from the ED "admit" decision) and ward notes.
CREATE TABLE bed_type (
  code text PRIMARY KEY,
  name text NOT NULL
);
INSERT INTO bed_type (code, name) VALUES ('general','General'), ('icu','ICU'), ('isolation','Isolation'), ('paediatric','Paediatric')
ON CONFLICT DO NOTHING;

CREATE TABLE bed (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  unit_code   text NOT NULL REFERENCES ring_subdivision(code) CHECK (unit_code LIKE 'Med%' AND unit_code NOT LIKE 'Med1%'),
  label       text NOT NULL,
  bed_type    text NOT NULL REFERENCES bed_type(code),
  tags        text[] NOT NULL DEFAULT '{}',
  row_no      int NOT NULL DEFAULT 1 CHECK (row_no BETWEEN 1 AND 50),
  col_no      int NOT NULL DEFAULT 1 CHECK (col_no BETWEEN 1 AND 50),
  active      boolean NOT NULL DEFAULT true,
  created_at  timestamptz NOT NULL DEFAULT now(),
  UNIQUE (facility_id, label)
);

CREATE TABLE bed_assignment (
  id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  bed_id      uuid NOT NULL REFERENCES bed(id),
  visit_id    uuid NOT NULL REFERENCES patient_visit(id),
  assigned_by uuid NOT NULL REFERENCES app_user(id),
  assigned_at timestamptz NOT NULL DEFAULT now(),
  released_at timestamptz
);
CREATE UNIQUE INDEX bed_one_occupant ON bed_assignment(bed_id) WHERE released_at IS NULL;
CREATE UNIQUE INDEX visit_one_bed ON bed_assignment(visit_id) WHERE released_at IS NULL;

CREATE TABLE admission_request (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  visit_id      uuid NOT NULL REFERENCES patient_visit(id),
  ed_episode_id uuid REFERENCES ed_episode(id),
  target_unit   text NOT NULL REFERENCES ring_subdivision(code),
  status        text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','admitted','cancelled')),
  note          text,
  requested_by  uuid NOT NULL REFERENCES app_user(id),
  requested_at  timestamptz NOT NULL DEFAULT now(),
  decided_by    uuid REFERENCES app_user(id),
  decided_at    timestamptz,
  cancel_reason text,
  version       int NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX admission_one_pending ON admission_request(visit_id) WHERE status = 'pending';

CREATE TABLE ward_note (
  id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  visit_id  uuid NOT NULL REFERENCES patient_visit(id),
  text      text NOT NULL,
  author_id uuid NOT NULL REFERENCES app_user(id),
  at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ward_note_visit_idx ON ward_note(visit_id, at);
