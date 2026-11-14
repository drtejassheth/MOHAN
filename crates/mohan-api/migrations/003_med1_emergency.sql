-- MOHAN 003: minimal patient identity (Adm1a), ED episodes & triage (Med1a), trauma (Med1b),
-- burns (Med1c), code runner (Med1d), clinical-content registry (Edu3d).

-- ---------- Edu3d clinical content registry (approval state per version) ----------
CREATE TABLE clinical_content_version (
  code           text NOT NULL,
  version        text NOT NULL,
  title          text NOT NULL,
  owner_code     text NOT NULL REFERENCES ring_subdivision(code),
  kind           text NOT NULL,
  status         text NOT NULL DEFAULT 'in_review' CHECK (status IN ('not_configured','in_review','approved','retired')),
  approved_by    uuid REFERENCES app_user(id),
  approved_at    timestamptz,
  approval_note  text,
  effective_from timestamptz,
  review_due     date,
  PRIMARY KEY (code, version),
  CHECK (status <> 'approved' OR (approved_by IS NOT NULL AND approved_at IS NOT NULL AND review_due IS NOT NULL))
);

-- ---------- Adm1a minimal patient identity (full MPI in Phase 2) ----------
CREATE TABLE id_sequence (
  facility_id uuid NOT NULL REFERENCES facility(id),
  name        text NOT NULL,
  next_value  bigint NOT NULL DEFAULT 1,
  PRIMARY KEY (facility_id, name)
);

CREATE TABLE patient (
  id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id             uuid NOT NULL REFERENCES organization(id),
  registered_facility_id uuid NOT NULL REFERENCES facility(id),
  uhid               text NOT NULL,
  name_known         boolean NOT NULL,
  given_name         text,
  family_name        text,
  alias              text,              -- e.g. "Unknown male 0007" for unidentified patients
  sex_admin          text NOT NULL CHECK (sex_admin IN ('male','female','other','unknown')),
  birth_date         date,
  age_estimate_years numeric(5,2) CHECK (age_estimate_years >= 0 AND age_estimate_years < 130),
  age_is_estimate    boolean NOT NULL DEFAULT true,
  phone              text,
  is_provisional     boolean NOT NULL DEFAULT true,
  created_by         uuid NOT NULL REFERENCES app_user(id),
  created_at         timestamptz NOT NULL DEFAULT now(),
  version            int NOT NULL DEFAULT 1,
  UNIQUE (org_id, uhid),
  CHECK (name_known = (given_name IS NOT NULL)),
  CHECK (name_known OR alias IS NOT NULL)
);
CREATE INDEX patient_name_idx ON patient(org_id, lower(family_name), lower(given_name));

-- ---------- Med1a ED episodes ----------
CREATE TABLE ed_episode (
  id                   uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id          uuid NOT NULL REFERENCES facility(id),
  patient_id           uuid NOT NULL REFERENCES patient(id),
  episode_no           text NOT NULL,
  arrival_at           timestamptz NOT NULL,
  arrival_mode         text NOT NULL CHECK (arrival_mode IN ('walk_in','ambulance','police','referred','other')),
  presentation         text NOT NULL CHECK (presentation IN ('medical','trauma','burn','cardiac_arrest')),
  complaint            text NOT NULL,
  mlc                  boolean NOT NULL DEFAULT false,
  mass_casualty        boolean NOT NULL DEFAULT false,
  status               text NOT NULL DEFAULT 'waiting'
                       CHECK (status IN ('waiting','triaged','in_treatment','disposition_decided','departed')),
  area                 text NOT NULL DEFAULT 'triage' CHECK (area IN ('triage','red','yellow','green','resus','observation')),
  triage_category      text CHECK (triage_category IN ('RED','YELLOW','GREEN')),
  triaged_at           timestamptz,
  assigned_doctor_id   uuid REFERENCES app_user(id),
  disposition          text CHECK (disposition IN ('admit','transfer_out','discharge','lama','absconded','death','to_ot')),
  disposition_note     text,
  disposition_at       timestamptz,
  departed_at          timestamptz,
  created_by           uuid NOT NULL REFERENCES app_user(id),
  version              int NOT NULL DEFAULT 1,
  UNIQUE (facility_id, episode_no),
  CHECK ((status = 'departed') = (departed_at IS NOT NULL)),
  CHECK (disposition IS NULL OR disposition_at IS NOT NULL)
);
-- One open ED episode per patient.
CREATE UNIQUE INDEX ed_episode_one_open ON ed_episode(patient_id) WHERE status <> 'departed';
CREATE INDEX ed_episode_board_idx ON ed_episode(facility_id, status);

CREATE TABLE ed_movement (
  id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  episode_id uuid NOT NULL REFERENCES ed_episode(id),
  field      text NOT NULL CHECK (field IN ('status','area','doctor','disposition')),
  from_value text,
  to_value   text,
  reason     text,
  actor_id   uuid NOT NULL REFERENCES app_user(id),
  at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ed_movement_episode_idx ON ed_movement(episode_id);

CREATE TABLE triage_assessment (
  id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id        uuid NOT NULL REFERENCES ed_episode(id),
  protocol_code     text NOT NULL,
  protocol_version  text NOT NULL,
  inputs            jsonb NOT NULL,
  suggested         text CHECK (suggested IN ('RED','YELLOW','GREEN')),
  suggestion_status text NOT NULL,
  reasons           text[] NOT NULL,
  missing           text[] NOT NULL,
  final_category    text NOT NULL CHECK (final_category IN ('RED','YELLOW','GREEN')),
  override_reason   text,
  assessed_by       uuid NOT NULL REFERENCES app_user(id),
  observed_at       timestamptz NOT NULL,
  recorded_at       timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (protocol_code, protocol_version) REFERENCES clinical_content_version(code, version),
  -- Departing from a computed suggestion requires a documented reason.
  CHECK (suggested IS NULL OR suggested = final_category OR override_reason IS NOT NULL)
);
CREATE INDEX triage_episode_idx ON triage_assessment(episode_id, recorded_at);

CREATE TABLE checklist_entry (
  id                bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  episode_id        uuid NOT NULL REFERENCES ed_episode(id),
  checklist_code    text NOT NULL,
  checklist_version text NOT NULL,
  item_id           text NOT NULL,
  state             text NOT NULL CHECK (state IN ('done','not_done','not_applicable')),
  note              text,
  recorded_by       uuid NOT NULL REFERENCES app_user(id),
  recorded_at       timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (checklist_code, checklist_version) REFERENCES clinical_content_version(code, version)
);
CREATE INDEX checklist_entry_idx ON checklist_entry(episode_id, checklist_code, item_id, id);

-- ---------- Med1b trauma ----------
CREATE TABLE trauma_assessment (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id   uuid NOT NULL REFERENCES ed_episode(id),
  mechanism    text NOT NULL,
  injury_at    timestamptz,
  injury_place text,
  occupational boolean NOT NULL DEFAULT false,
  gcs_e        text NOT NULL CHECK (gcs_e IN ('1','2','3','4','NT')),
  gcs_v        text NOT NULL CHECK (gcs_v IN ('1','2','3','4','5','NT')),
  gcs_m        text NOT NULL CHECK (gcs_m IN ('1','2','3','4','5','6','NT')),
  gcs_total    int CHECK (gcs_total BETWEEN 3 AND 15),
  shock_inputs jsonb NOT NULL,
  shock_class  int CHECK (shock_class BETWEEN 1 AND 4),
  response     text CHECK (response IN ('rapid','transient','none')),
  pathways     text[] NOT NULL DEFAULT '{}',
  notes        text,
  protocols    jsonb NOT NULL,
  recorded_by  uuid NOT NULL REFERENCES app_user(id),
  recorded_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX trauma_assessment_idx ON trauma_assessment(episode_id, recorded_at);

CREATE TABLE mtp_activation (
  id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id          uuid NOT NULL REFERENCES ed_episode(id),
  reason              text NOT NULL,
  shock_class         int,
  activated_by        uuid NOT NULL REFERENCES app_user(id),
  activated_at        timestamptz NOT NULL DEFAULT now(),
  task_id             uuid REFERENCES task(id),
  deactivated_by      uuid REFERENCES app_user(id),
  deactivated_at      timestamptz,
  deactivation_reason text,
  CHECK ((deactivated_at IS NULL) = (deactivated_by IS NULL)),
  CHECK (deactivated_at IS NULL OR deactivation_reason IS NOT NULL)
);
CREATE UNIQUE INDEX mtp_one_active ON mtp_activation(episode_id) WHERE deactivated_at IS NULL;

-- ---------- Med1c burns ----------
CREATE TABLE burn_assessment (
  id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id       uuid NOT NULL REFERENCES ed_episode(id),
  injury_at        timestamptz,
  mechanism        text NOT NULL CHECK (mechanism IN ('flame','scald','contact','chemical','electrical','lightning','radiation','other')),
  age_years        numeric(5,2),
  weight_kg        numeric(6,2) CHECK (weight_kg > 0),
  method           text NOT NULL CHECK (method IN ('rule_of_nines','lund_browder')),
  age_band         text,
  regions          jsonb NOT NULL,
  palms            jsonb,
  tbsa             numeric(5,2) NOT NULL CHECK (tbsa BETWEEN 0 AND 100),
  tbsa_detail      jsonb NOT NULL,
  flags            text[] NOT NULL DEFAULT '{}',
  regular_dressing boolean NOT NULL,
  care_level       text NOT NULL,
  care_reasons     text[] NOT NULL,
  protocols        jsonb NOT NULL,
  recorded_by      uuid NOT NULL REFERENCES app_user(id),
  recorded_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX burn_assessment_idx ON burn_assessment(episode_id, recorded_at);

CREATE TABLE burn_fluid_plan (
  id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id         uuid NOT NULL REFERENCES ed_episode(id),
  assessment_id      uuid NOT NULL REFERENCES burn_assessment(id),
  protocol_code      text NOT NULL,
  protocol_version   text NOT NULL,
  inputs             jsonb NOT NULL,
  result             jsonb NOT NULL,
  status             text NOT NULL DEFAULT 'estimate' CHECK (status IN ('estimate','authorized','superseded')),
  created_by         uuid NOT NULL REFERENCES app_user(id),
  created_at         timestamptz NOT NULL DEFAULT now(),
  authorized_by      uuid REFERENCES app_user(id),
  authorized_at      timestamptz,
  authorization_note text,
  FOREIGN KEY (protocol_code, protocol_version) REFERENCES clinical_content_version(code, version),
  CHECK (status <> 'authorized' OR authorized_by IS NOT NULL)
);
CREATE UNIQUE INDEX burn_fluid_one_authorized ON burn_fluid_plan(episode_id) WHERE status = 'authorized';

CREATE TABLE fluid_administration (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id   uuid NOT NULL REFERENCES ed_episode(id),
  kind         text NOT NULL CHECK (kind IN ('resuscitation','maintenance','bolus','other')),
  fluid        text NOT NULL,
  volume_ml    int NOT NULL CHECK (volume_ml > 0 AND volume_ml <= 10000),
  started_at   timestamptz NOT NULL,
  ended_at     timestamptz,
  recorded_by  uuid NOT NULL REFERENCES app_user(id),
  recorded_at  timestamptz NOT NULL DEFAULT now(),
  voided_by    uuid REFERENCES app_user(id),
  voided_at    timestamptz,
  void_reason  text,
  CHECK (ended_at IS NULL OR ended_at >= started_at),
  CHECK ((voided_at IS NULL) = (void_reason IS NULL))
);
CREATE INDEX fluid_admin_idx ON fluid_administration(episode_id, started_at);

CREATE TABLE burn_sepsis_screen (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  episode_id  uuid NOT NULL REFERENCES ed_episode(id),
  criteria    text[] NOT NULL,
  counted     int NOT NULL,
  suspected   boolean NOT NULL,
  notes       text[] NOT NULL,
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now()
);

-- ---------- Med1d code runner ----------
CREATE TABLE code_session (
  id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id      uuid NOT NULL REFERENCES facility(id),
  patient_id       uuid NOT NULL REFERENCES patient(id),
  episode_id       uuid REFERENCES ed_episode(id),
  population       text NOT NULL CHECK (population IN ('adult','paediatric')),
  location         text NOT NULL,
  started_at       timestamptz NOT NULL,
  started_by       uuid NOT NULL REFERENCES app_user(id),
  scribe_id        uuid NOT NULL REFERENCES app_user(id),
  team             jsonb NOT NULL DEFAULT '{}',
  status           text NOT NULL DEFAULT 'active' CHECK (status IN ('active','ended')),
  outcome          text CHECK (outcome IN ('rosc_sustained','death','transferred_ongoing','stopped_other')),
  ended_at         timestamptz,
  ended_by         uuid REFERENCES app_user(id),
  protocol_code    text NOT NULL,
  protocol_version text NOT NULL,
  version          int NOT NULL DEFAULT 1,
  FOREIGN KEY (protocol_code, protocol_version) REFERENCES clinical_content_version(code, version),
  CHECK ((status = 'ended') = (outcome IS NOT NULL AND ended_at IS NOT NULL))
);
CREATE UNIQUE INDEX code_one_active_per_patient ON code_session(patient_id) WHERE status = 'active';

CREATE TABLE code_event (
  id          uuid PRIMARY KEY,           -- generated by the client: retries are idempotent
  session_id  uuid NOT NULL REFERENCES code_session(id),
  kind        text NOT NULL CHECK (kind IN ('cpr_start','cpr_pause','rhythm_check','shock','drug','airway','access','etco2','rosc','reversible_cause','note','termination')),
  data        jsonb NOT NULL DEFAULT '{}',
  t_offset_ms bigint NOT NULL CHECK (t_offset_ms >= 0),
  occurred_at timestamptz NOT NULL,
  entry_mode  text NOT NULL CHECK (entry_mode IN ('live','back_entry')),
  entry_note  text,
  recorded_by uuid NOT NULL REFERENCES app_user(id),
  recorded_at timestamptz NOT NULL DEFAULT now(),
  voided_by   uuid REFERENCES app_user(id),
  voided_at   timestamptz,
  void_reason text,
  CHECK (entry_mode = 'live' OR entry_note IS NOT NULL),
  CHECK ((voided_at IS NULL) = (void_reason IS NULL))
);
CREATE INDEX code_event_session_idx ON code_event(session_id, t_offset_ms);

CREATE TABLE code_scribe_change (
  id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  session_id uuid NOT NULL REFERENCES code_session(id),
  from_user  uuid NOT NULL REFERENCES app_user(id),
  to_user    uuid NOT NULL REFERENCES app_user(id),
  reason     text NOT NULL,
  at         timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE code_debrief (
  session_id   uuid PRIMARY KEY REFERENCES code_session(id),
  went_well    text,
  to_improve   text,
  actions      text,
  recorded_by  uuid NOT NULL REFERENCES app_user(id),
  recorded_at  timestamptz NOT NULL DEFAULT now()
);

-- Cross-ring tasks may reference the clinical subject they are about (e.g. an ED episode).
ALTER TABLE task ADD COLUMN subject_type text CHECK (subject_type IN ('ed_episode','code_session'));
ALTER TABLE task ADD COLUMN subject_id uuid;
CREATE INDEX task_subject_idx ON task(subject_type, subject_id);
