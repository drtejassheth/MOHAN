-- MOHAN 002: Adm4a item master (Phase 1 master data). Owner: Adm4a.
CREATE TABLE item (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  code          text NOT NULL CHECK (code ~ '^[A-Z0-9][A-Z0-9-]{1,31}$'),
  name          text NOT NULL,
  item_type     text NOT NULL CHECK (item_type IN ('drug','consumable','implant','cssd_consumable','kitchen','spare','other')),
  base_unit     text NOT NULL,
  storage       text,
  reorder_level numeric(12,3) CHECK (reorder_level >= 0),
  status        text NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
  version       int NOT NULL DEFAULT 1,
  created_by    uuid NOT NULL REFERENCES app_user(id),
  created_at    timestamptz NOT NULL DEFAULT now(),
  UNIQUE (facility_id, code)
);
