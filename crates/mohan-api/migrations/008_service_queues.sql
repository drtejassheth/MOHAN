-- Service queues (OpenMRS-style): every placement in a non-emergency section is also a queue entry with a
-- token number for the day, a priority, and a status — waiting, or in service (called to a room).
ALTER TABLE patient_visit
  ADD COLUMN queue_status text NOT NULL DEFAULT 'waiting' CHECK (queue_status IN ('waiting','in_service')),
  ADD COLUMN priority     text NOT NULL DEFAULT 'routine' CHECK (priority IN ('emergency','urgent','routine')),
  ADD COLUMN token        int,
  ADD COLUMN room         text,
  ADD COLUMN called_at    timestamptz,
  ADD COLUMN called_by    uuid REFERENCES app_user(id);

-- One row each time a patient is called: the basis for "seen today" and average waiting time.
CREATE TABLE queue_call (
  id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  facility_id uuid NOT NULL REFERENCES facility(id),
  visit_id    uuid NOT NULL REFERENCES patient_visit(id),
  unit_code   text NOT NULL,
  waited_from timestamptz NOT NULL,
  called_at   timestamptz NOT NULL DEFAULT now(),
  room        text,
  called_by   uuid NOT NULL REFERENCES app_user(id)
);
CREATE INDEX queue_call_unit_idx ON queue_call(facility_id, unit_code, called_at);
