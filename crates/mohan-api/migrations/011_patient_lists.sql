-- Patient lists (OpenMRS patient list management): named lists of patients, shared within a facility.
CREATE TABLE patient_list (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  name        text NOT NULL,
  description text,
  owner_id    uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  deleted_at  timestamptz
);
CREATE UNIQUE INDEX patient_list_name_unique ON patient_list(facility_id, lower(name)) WHERE deleted_at IS NULL;

CREATE TABLE patient_list_member (
  list_id    uuid NOT NULL REFERENCES patient_list(id),
  patient_id uuid NOT NULL REFERENCES patient(id),
  added_by   uuid NOT NULL REFERENCES app_user(id),
  added_at   timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (list_id, patient_id)
);
