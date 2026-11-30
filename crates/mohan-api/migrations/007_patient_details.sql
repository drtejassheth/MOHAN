-- Full patient details (OpenMRS-style registration): address, national health ID (ABHA), another ID,
-- next of kin, and who confirmed the identity. Names, sex, age and phone already exist.
ALTER TABLE patient
  ADD COLUMN address_line   text,
  ADD COLUMN city_village   text,
  ADD COLUMN district       text,
  ADD COLUMN state          text,
  ADD COLUMN pin_code       text CHECK (pin_code ~ '^[1-9][0-9]{5}$'),
  ADD COLUMN abha_number    text CHECK (abha_number ~ '^[0-9]{14}$'),
  ADD COLUMN other_id_type  text,
  ADD COLUMN other_id_value text,
  ADD COLUMN kin_name       text,
  ADD COLUMN kin_relation   text,
  ADD COLUMN kin_phone      text,
  ADD COLUMN verified_at    timestamptz,
  ADD COLUMN verified_by    uuid REFERENCES app_user(id),
  ADD COLUMN updated_at     timestamptz;
-- One patient per ABHA number in an organisation: a second registration with the same number is a duplicate.
CREATE UNIQUE INDEX patient_abha_unique ON patient(org_id, abha_number) WHERE abha_number IS NOT NULL;
CREATE INDEX patient_phone_idx ON patient(org_id, phone);
