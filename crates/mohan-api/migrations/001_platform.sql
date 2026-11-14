-- MOHAN 001: organization scope, ring catalog, identity, audit, outbox/inbox, tasks.
-- Owners: Adm1a (locations), Adm3a (identity), Adm3c (tasks/outbox/catalog), Adm3d (audit).

-- ---------- Organization / facility / location (Adm1a) ----------
CREATE TABLE organization (
  id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  code       text NOT NULL UNIQUE,
  name       text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE facility (
  id        uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id    uuid NOT NULL REFERENCES organization(id),
  code      text NOT NULL,
  name      text NOT NULL,
  timezone  text NOT NULL DEFAULT 'Asia/Kolkata',
  currency  char(3) NOT NULL DEFAULT 'INR',
  UNIQUE (org_id, code),
  UNIQUE (id, org_id)
);

CREATE TABLE location (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  parent_id   uuid REFERENCES location(id),
  kind        text NOT NULL CHECK (kind IN ('building','department','ward','room','bed')),
  code        text NOT NULL,
  name        text NOT NULL,
  status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
  UNIQUE (facility_id, code)
);
CREATE INDEX location_parent_idx ON location(parent_id);

-- Enforce the physical hierarchy: building > department > ward > room > bed (rooms/beds may sit directly under a ward/department).
CREATE FUNCTION location_parent_check() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p_kind text; p_fac uuid;
BEGIN
  IF NEW.parent_id IS NULL THEN
    IF NEW.kind <> 'building' THEN RAISE EXCEPTION 'location % (%) requires a parent', NEW.code, NEW.kind; END IF;
    RETURN NEW;
  END IF;
  SELECT kind, facility_id INTO p_kind, p_fac FROM location WHERE id = NEW.parent_id;
  IF p_fac <> NEW.facility_id THEN RAISE EXCEPTION 'parent location belongs to another facility'; END IF;
  IF NOT ((NEW.kind = 'department' AND p_kind = 'building')
       OR (NEW.kind = 'ward'       AND p_kind = 'department')
       OR (NEW.kind = 'room'       AND p_kind IN ('ward','department'))
       OR (NEW.kind = 'bed'        AND p_kind IN ('room','ward'))) THEN
    RAISE EXCEPTION 'invalid location hierarchy: % under %', NEW.kind, p_kind;
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER location_parent_check BEFORE INSERT OR UPDATE ON location
  FOR EACH ROW EXECUTE FUNCTION location_parent_check();

-- ---------- Fixed ring catalog: 4 rings x 4 divisions x 4 subdivisions (Adm3c) ----------
CREATE TABLE ring (
  code    text PRIMARY KEY CHECK (code IN ('Med','Mnt','Adm','Edu')),
  ordinal smallint NOT NULL UNIQUE CHECK (ordinal BETWEEN 1 AND 4),
  name    text NOT NULL
);

CREATE TABLE ring_division (
  code      text PRIMARY KEY,
  ring_code text NOT NULL REFERENCES ring(code),
  ordinal   smallint NOT NULL CHECK (ordinal BETWEEN 1 AND 4),
  name      text NOT NULL,
  UNIQUE (ring_code, ordinal),
  CHECK (code = ring_code || ordinal::text)
);

CREATE TABLE ring_subdivision (
  code          text PRIMARY KEY,
  division_code text NOT NULL REFERENCES ring_division(code),
  letter        char(1) NOT NULL CHECK (letter IN ('a','b','c','d')),
  name          text NOT NULL,
  phase         smallint NOT NULL CHECK (phase BETWEEN 0 AND 7),
  UNIQUE (division_code, letter),
  CHECK (code = division_code || letter)
);

-- Structure above makes a fifth branch impossible; this verifies completeness (exactly 4/16/64).
CREATE FUNCTION mohan_validate_catalog() RETURNS text LANGUAGE plpgsql AS $$
DECLARE n_r int; n_d int; n_s int; bad int;
BEGIN
  SELECT count(*) INTO n_r FROM ring;
  SELECT count(*) INTO n_d FROM ring_division;
  SELECT count(*) INTO n_s FROM ring_subdivision;
  SELECT count(*) INTO bad FROM (
    SELECT r.code FROM ring r LEFT JOIN ring_division d ON d.ring_code = r.code GROUP BY r.code HAVING count(d.code) <> 4
    UNION ALL
    SELECT d.code FROM ring_division d LEFT JOIN ring_subdivision s ON s.division_code = d.code GROUP BY d.code HAVING count(s.code) <> 4
  ) x;
  IF n_r <> 4 OR n_d <> 16 OR n_s <> 64 OR bad > 0 THEN
    RAISE EXCEPTION 'ring catalog incomplete: % rings, % divisions, % subdivisions, % malformed parents', n_r, n_d, n_s, bad;
  END IF;
  RETURN 'ok';
END $$;

-- ---------- Identity and access (Adm3a) ----------
CREATE TABLE app_user (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id        uuid NOT NULL REFERENCES organization(id),
  username      text NOT NULL,
  display_name  text NOT NULL,
  password_hash text,                       -- dev-local identity only; OIDC users have NULL
  status        text NOT NULL DEFAULT 'active' CHECK (status IN ('active','locked','disabled')),
  failed_logins int NOT NULL DEFAULT 0,
  created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX app_user_username_uq ON app_user(org_id, lower(username));

CREATE TABLE role (
  code        text PRIMARY KEY,
  name        text NOT NULL,
  description text NOT NULL DEFAULT ''
);

CREATE TABLE permission (
  code        text PRIMARY KEY,
  owner_code  text NOT NULL REFERENCES ring_subdivision(code),
  description text NOT NULL,
  CHECK (code LIKE owner_code || ':%')
);

CREATE TABLE role_permission (
  role_code       text NOT NULL REFERENCES role(code),
  permission_code text NOT NULL REFERENCES permission(code),
  PRIMARY KEY (role_code, permission_code)
);

-- Roles are granted per facility: a role at FAC-01 confers nothing at FAC-02.
CREATE TABLE user_role (
  user_id     uuid NOT NULL REFERENCES app_user(id),
  role_code   text NOT NULL REFERENCES role(code),
  facility_id uuid NOT NULL REFERENCES facility(id),
  valid_from  timestamptz NOT NULL DEFAULT now(),
  valid_to    timestamptz,
  PRIMARY KEY (user_id, role_code, facility_id)
);

CREATE TABLE session (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  token_hash   text NOT NULL UNIQUE,
  user_id      uuid NOT NULL REFERENCES app_user(id),
  facility_id  uuid NOT NULL REFERENCES facility(id),
  client       text,
  created_at   timestamptz NOT NULL DEFAULT now(),
  last_seen_at timestamptz NOT NULL DEFAULT now(),
  expires_at   timestamptz NOT NULL,
  revoked_at   timestamptz
);
CREATE INDEX session_user_idx ON session(user_id);

CREATE TABLE break_glass_grant (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id        uuid NOT NULL REFERENCES app_user(id),
  facility_id    uuid NOT NULL REFERENCES facility(id),
  session_id     uuid NOT NULL REFERENCES session(id),
  patient_ref    text NOT NULL,
  reason         text NOT NULL CHECK (length(reason) >= 10),
  permissions    text[] NOT NULL,
  granted_at     timestamptz NOT NULL DEFAULT now(),
  expires_at     timestamptz NOT NULL,
  revoked_at     timestamptz,
  review_outcome text CHECK (review_outcome IN ('appropriate','inappropriate','needs_followup')),
  reviewed_by    uuid REFERENCES app_user(id),
  reviewed_at    timestamptz,
  review_note    text,
  CHECK (expires_at > granted_at AND expires_at <= granted_at + interval '60 minutes'),
  CHECK (reviewed_by IS NULL OR reviewed_by <> user_id)
);
CREATE INDEX break_glass_active_idx ON break_glass_grant(user_id, expires_at);

-- ---------- Audit (Adm3d): append-only, hash-chained ----------
CREATE TABLE audit_event (
  id             bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  occurred_at    timestamptz NOT NULL,
  org_id         uuid,
  facility_id    uuid,
  actor_type     text NOT NULL CHECK (actor_type IN ('user','service','anonymous')),
  actor_id       text,
  actor_roles    text[] NOT NULL DEFAULT '{}',
  session_id     uuid,
  action         text NOT NULL,
  resource_type  text,
  resource_id    text,
  outcome        text NOT NULL CHECK (outcome IN ('success','denied','failure')),
  reason         text,
  break_glass_id uuid,
  correlation_id text NOT NULL,
  source         text NOT NULL,
  details        jsonb NOT NULL DEFAULT '{}',
  prev_hash      text NOT NULL,
  hash           text NOT NULL
);
CREATE INDEX audit_event_resource_idx ON audit_event(resource_type, resource_id);
CREATE INDEX audit_event_actor_idx ON audit_event(actor_id, occurred_at);

CREATE TABLE audit_chain_head (
  id        smallint PRIMARY KEY CHECK (id = 1),
  last_id   bigint NOT NULL DEFAULT 0,
  last_hash text NOT NULL
);
INSERT INTO audit_chain_head(id, last_hash) VALUES (1, 'GENESIS');

CREATE FUNCTION audit_event_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'audit_event is append-only'; END $$;
CREATE TRIGGER audit_event_no_update BEFORE UPDATE OR DELETE ON audit_event
  FOR EACH ROW EXECUTE FUNCTION audit_event_immutable();
CREATE TRIGGER audit_event_no_truncate BEFORE TRUNCATE ON audit_event
  FOR EACH STATEMENT EXECUTE FUNCTION audit_event_immutable();

-- ---------- Idempotency (API-01) ----------
CREATE TABLE idempotency_record (
  user_id      uuid NOT NULL REFERENCES app_user(id),
  key          uuid NOT NULL,
  operation    text NOT NULL,
  request_hash text NOT NULL,
  status_code  int,
  response     jsonb,
  created_at   timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, key)
);

-- ---------- Outbox / inbox (FLOW-01) ----------
CREATE TABLE outbox_event (
  event_id          uuid PRIMARY KEY,
  type              text NOT NULL,
  schema_version    int NOT NULL,
  occurred_at       timestamptz NOT NULL,
  recorded_at       timestamptz NOT NULL DEFAULT clock_timestamp(),
  seq               bigint GENERATED ALWAYS AS IDENTITY,
  org_id            uuid NOT NULL,
  facility_id       uuid NOT NULL,
  aggregate_type    text NOT NULL,
  aggregate_id      text NOT NULL,
  aggregate_version int NOT NULL,
  actor_ref         text NOT NULL,
  correlation_id    text NOT NULL,
  causation_id      text,
  origin_code       text NOT NULL REFERENCES ring_subdivision(code),
  target_code       text REFERENCES ring_subdivision(code),
  payload           jsonb NOT NULL,
  published_at      timestamptz,
  attempts          int NOT NULL DEFAULT 0,
  next_attempt_at   timestamptz NOT NULL DEFAULT now(),
  last_error        text,
  dead_lettered_at  timestamptz,
  UNIQUE (aggregate_type, aggregate_id, aggregate_version, type)
);
CREATE INDEX outbox_pending_idx ON outbox_event(seq) WHERE published_at IS NULL AND dead_lettered_at IS NULL;

CREATE TABLE inbox_record (
  consumer     text NOT NULL,
  event_id     uuid NOT NULL REFERENCES outbox_event(event_id),
  processed_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (consumer, event_id)
);

-- ---------- Cross-ring tasks (Adm3c) ----------
CREATE TABLE task (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id    uuid NOT NULL REFERENCES facility(id),
  origin_code    text NOT NULL REFERENCES ring_subdivision(code),
  target_code    text NOT NULL REFERENCES ring_subdivision(code),
  title          text NOT NULL,
  priority       text NOT NULL CHECK (priority IN ('routine','urgent','emergency')),
  status         text NOT NULL DEFAULT 'requested'
                 CHECK (status IN ('requested','accepted','in_progress','completed','failed','cancelled','compensated')),
  version        int NOT NULL DEFAULT 1,
  created_by     uuid NOT NULL REFERENCES app_user(id),
  assigned_to    uuid REFERENCES app_user(id),
  correlation_id text NOT NULL,
  created_at     timestamptz NOT NULL DEFAULT now(),
  updated_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX task_target_idx ON task(facility_id, target_code, status);

CREATE TABLE task_transition (
  id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  task_id    uuid NOT NULL REFERENCES task(id),
  from_state text,
  to_state   text NOT NULL,
  actor_id   uuid NOT NULL REFERENCES app_user(id),
  reason     text,
  at         timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE notification (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  target_code text NOT NULL REFERENCES ring_subdivision(code),
  kind        text NOT NULL,
  title       text NOT NULL,
  ref_type    text NOT NULL,
  ref_id      text NOT NULL,
  source_event_id uuid NOT NULL REFERENCES outbox_event(event_id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  UNIQUE (source_event_id, target_code)
);
