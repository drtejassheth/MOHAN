-- Operation theatre list, clinical forms, patient reminders, staff credentials and duty roster
-- (features modelled on OpenMRS operation theater, form builder / form engine / fast data entry,
-- patient communications and provider management).

CREATE TABLE surgery (
  id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id     uuid NOT NULL REFERENCES facility(id),
  patient_id      uuid NOT NULL REFERENCES patient(id),
  procedure_name  text NOT NULL,
  theatre         text NOT NULL,
  surgeon         text NOT NULL,
  anaesthesia     text NOT NULL CHECK (anaesthesia IN ('general','spinal','regional','local','sedation')),
  starts_at       timestamptz NOT NULL,
  duration_min    int NOT NULL CHECK (duration_min BETWEEN 10 AND 720),
  status          text NOT NULL DEFAULT 'scheduled' CHECK (status IN ('scheduled','in_theatre','done','cancelled')),
  started_at      timestamptz,
  ended_at        timestamptz,
  cancel_reason   text,
  notes           text,
  created_by      uuid NOT NULL REFERENCES app_user(id),
  created_at      timestamptz NOT NULL DEFAULT now(),
  version         int NOT NULL DEFAULT 1
);
CREATE INDEX surgery_day_idx ON surgery(facility_id, starts_at);

-- A form: fields [{key, label, type: text|number|choice|yesno|date|note, options, unit, required, min, max}].
CREATE TABLE form_def (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id  uuid NOT NULL REFERENCES facility(id),
  name         text NOT NULL,
  description  text,
  unit_code    text REFERENCES ring_subdivision(code),
  fields       jsonb NOT NULL DEFAULT '[]',
  status       text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','published','retired')),
  version      int NOT NULL DEFAULT 1,
  created_by   uuid NOT NULL REFERENCES app_user(id),
  created_at   timestamptz NOT NULL DEFAULT now(),
  published_by uuid REFERENCES app_user(id),
  published_at timestamptz
);
CREATE UNIQUE INDEX form_def_name_uq ON form_def(facility_id, lower(name)) WHERE status <> 'retired';

CREATE TABLE form_response (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  form_id     uuid NOT NULL REFERENCES form_def(id),
  form_version int NOT NULL,
  patient_id  uuid NOT NULL REFERENCES patient(id),
  visit_id    uuid REFERENCES patient_visit(id),
  answers     jsonb NOT NULL,
  entered_by  uuid NOT NULL REFERENCES app_user(id),
  entered_at  timestamptz NOT NULL DEFAULT now(),
  back_entry  boolean NOT NULL DEFAULT false
);
CREATE INDEX form_response_patient_idx ON form_response(patient_id, entered_at DESC);

-- Messages to patients (appointment reminders, follow-ups). Sent by staff (SMS / WhatsApp link) until a
-- gateway is connected.
CREATE TABLE patient_message (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  patient_id  uuid NOT NULL REFERENCES patient(id),
  phone       text NOT NULL,
  kind        text NOT NULL CHECK (kind IN ('appointment','follow_up','result','other')),
  ref_id      text,
  text        text NOT NULL,
  send_after  timestamptz NOT NULL DEFAULT now(),
  status      text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','sent','cancelled')),
  channel     text CHECK (channel IN ('sms','whatsapp','call')),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  sent_by     uuid REFERENCES app_user(id),
  sent_at     timestamptz
);
CREATE INDEX patient_message_due_idx ON patient_message(facility_id, status, send_after);

-- Staff credentials (registration with a council, specialty, licence validity).
CREATE TABLE staff_profile (
  user_id        uuid PRIMARY KEY REFERENCES app_user(id),
  cadre          text NOT NULL CHECK (cadre IN ('doctor','nurse','technician','pharmacist','admin','support','other')),
  specialty      text,
  qualification  text,
  council        text,
  registration_no text,
  valid_until    date,
  phone          text,
  supervisor_id  uuid REFERENCES app_user(id),
  updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE duty_shift (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  day         date NOT NULL,
  shift       text NOT NULL CHECK (shift IN ('morning','evening','night','on_call','off')),
  unit_code   text REFERENCES ring_subdivision(code),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  UNIQUE (facility_id, user_id, day)
);
