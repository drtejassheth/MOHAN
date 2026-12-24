-- Registers: the hospital's logbooks (equipment, servicing, steriliser loads, gas checks, the waste register,
-- incidents, claims, certificates, consents, deliveries, blood stock, training…). What each register holds is
-- described in the program (mohan-core/src/registers.rs); the entries are kept here.
CREATE TABLE register_entry (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  register    text NOT NULL,
  entry_no    text,
  title       text NOT NULL,
  status      text NOT NULL,
  closed      boolean NOT NULL DEFAULT false,
  data        jsonb NOT NULL DEFAULT '{}'::jsonb,
  due_on      date,
  patient_id  uuid REFERENCES patient(id),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  updated_by  uuid REFERENCES app_user(id),
  updated_at  timestamptz NOT NULL DEFAULT now(),
  version     int NOT NULL DEFAULT 1
);
CREATE INDEX register_entry_list_idx ON register_entry(facility_id, register, closed, updated_at DESC);
CREATE INDEX register_entry_due_idx ON register_entry(facility_id, due_on) WHERE due_on IS NOT NULL AND NOT closed;
CREATE INDEX register_entry_patient_idx ON register_entry(patient_id) WHERE patient_id IS NOT NULL;
CREATE UNIQUE INDEX register_entry_no_idx ON register_entry(facility_id, entry_no) WHERE entry_no IS NOT NULL;

-- What happened to an entry, in order: made, changed, moved to another status, a note added.
CREATE TABLE register_event (
  id       uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  entry_id uuid NOT NULL REFERENCES register_entry(id),
  at       timestamptz NOT NULL DEFAULT now(),
  by_user  uuid NOT NULL REFERENCES app_user(id),
  kind     text NOT NULL CHECK (kind IN ('created','changed','status','note')),
  note     text
);
CREATE INDEX register_event_entry_idx ON register_event(entry_id, at);
