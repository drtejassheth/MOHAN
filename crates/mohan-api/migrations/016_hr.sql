-- HR and payroll (Adm1c staff records, Adm2d pay). The feature set is modelled on Frappe HRMS (GPL-3.0):
-- staff records and lifecycle, leave, attendance and shifts, expense claims, hiring, appraisal, training,
-- payroll and final settlement. Every table and rule here is MOHAN's own.
-- Money is in paise. A staff member is an app_user; these tables hang off user_id.

-- ---------------- staff record and lifecycle ----------------
CREATE TABLE hr_employee (
  user_id         uuid PRIMARY KEY REFERENCES app_user(id),
  facility_id     uuid NOT NULL REFERENCES facility(id),
  employee_no     text NOT NULL UNIQUE,
  joined_on       date NOT NULL,
  confirmed_on    date,
  employment_type text NOT NULL DEFAULT 'full_time' CHECK (employment_type IN ('full_time','part_time','contract','intern','visiting')),
  designation     text,
  grade           text,
  unit_code       text REFERENCES ring_subdivision(code),
  status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active','notice','left')),
  last_day        date,
  exit_reason     text,
  gender          text CHECK (gender IN ('female','male','other')),
  birth_date      date,
  emergency_name  text,
  emergency_phone text,
  pay_mode        text NOT NULL DEFAULT 'bank' CHECK (pay_mode IN ('bank','cash','cheque')),
  bank_name       text,
  bank_account    text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_employee_facility_idx ON hr_employee(facility_id, status);

-- Promotions, transfers, confirmations, pay changes, notice and leaving: the staff member's history.
CREATE TABLE hr_staff_event (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id      uuid NOT NULL REFERENCES app_user(id),
  kind         text NOT NULL CHECK (kind IN ('joined','confirmed','promotion','transfer','pay_change','notice','left','note')),
  effective_on date NOT NULL,
  summary      text NOT NULL,
  details      jsonb NOT NULL DEFAULT '{}',
  created_by   uuid NOT NULL REFERENCES app_user(id),
  created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_staff_event_user_idx ON hr_staff_event(user_id, effective_on);

-- Joining and leaving checklists. A step owned by a section is sent to that section as a task.
CREATE TABLE hr_checklist_template (
  id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  kind       text NOT NULL CHECK (kind IN ('joining','leaving')),
  title      text NOT NULL,
  owner_code text,   -- a section code; not a foreign key because the catalog is loaded after the migrations
  sort       int NOT NULL DEFAULT 0,
  active     boolean NOT NULL DEFAULT true,
  UNIQUE (kind, title)
);
INSERT INTO hr_checklist_template (kind, title, owner_code, sort) VALUES
  ('joining', 'Verify certificates and registration', NULL, 1),
  ('joining', 'Create login and access', 'Adm3a', 2),
  ('joining', 'Pre-employment health check', 'Adm1d', 3),
  ('joining', 'Issue ID card and uniform', 'Adm4d', 4),
  ('joining', 'Induction training', 'Edu1a', 5),
  ('joining', 'Bank details and salary set-up', 'Adm2d', 6),
  ('leaving', 'Hand over duties', NULL, 1),
  ('leaving', 'Exit interview', NULL, 2),
  ('leaving', 'Return ID card and hospital property', 'Adm4d', 3),
  ('leaving', 'Close login and access', 'Adm3a', 4),
  ('leaving', 'Final settlement', 'Adm2d', 5);

CREATE TABLE hr_checklist_item (
  id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    uuid NOT NULL REFERENCES app_user(id),
  kind       text NOT NULL CHECK (kind IN ('joining','leaving')),
  title      text NOT NULL,
  owner_code text REFERENCES ring_subdivision(code),
  task_id    uuid REFERENCES task(id),
  done_at    timestamptz,
  done_by    uuid REFERENCES app_user(id),
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (user_id, kind, title)
);

CREATE TABLE hr_document (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  kind        text NOT NULL CHECK (kind IN ('offer','contract','certificate','registration','identity','insurance','other')),
  title       text NOT NULL,
  valid_until date,
  note        text,
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_document_user_idx ON hr_document(user_id);

CREATE TABLE hr_staff_skill (
  user_id     uuid NOT NULL REFERENCES app_user(id),
  skill       text NOT NULL,
  level       int NOT NULL CHECK (level BETWEEN 1 AND 5),
  assessed_on date NOT NULL DEFAULT current_date,
  assessed_by uuid NOT NULL REFERENCES app_user(id),
  PRIMARY KEY (user_id, skill)
);

CREATE TABLE hr_grievance (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  case_no     text NOT NULL,
  raised_by   uuid NOT NULL REFERENCES app_user(id),
  kind        text NOT NULL CHECK (kind IN ('workplace','conduct','pay','safety','workload','other')),
  subject     text NOT NULL,
  description text NOT NULL,
  status      text NOT NULL DEFAULT 'open' CHECK (status IN ('open','looking_into','resolved','closed')),
  resolution  text,
  handled_by  uuid REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  closed_at   timestamptz,
  UNIQUE (facility_id, case_no)
);

-- ---------------- leave ----------------
CREATE TABLE hr_leave_type (
  code          text PRIMARY KEY,
  name          text NOT NULL,
  days_per_year numeric(5,1) NOT NULL DEFAULT 0,   -- 0 = given case by case
  paid          boolean NOT NULL DEFAULT true,
  needs_balance boolean NOT NULL DEFAULT true,     -- false = can be taken without an allowance (leave without pay)
  carry_max     numeric(5,1) NOT NULL DEFAULT 0,   -- unused days that move to the next year
  encashable    boolean NOT NULL DEFAULT false,
  max_at_once   numeric(5,1),
  active        boolean NOT NULL DEFAULT true,
  sort          int NOT NULL DEFAULT 0
);
-- EXAMPLE allowances. The hospital's own leave rules replace these (Staff > Leave > Types).
INSERT INTO hr_leave_type (code, name, days_per_year, paid, needs_balance, carry_max, encashable, max_at_once, sort) VALUES
  ('CL',  'Casual leave',       12, true,  true,  0,  false, 3,    1),
  ('SL',  'Sick leave',         12, true,  true,  0,  false, NULL, 2),
  ('EL',  'Earned leave',       15, true,  true,  30, true,  NULL, 3),
  ('CO',  'Compensatory off',   0,  true,  true,  0,  false, NULL, 4),
  ('ML',  'Maternity leave',    0,  true,  true,  0,  false, NULL, 5),
  ('PL',  'Paternity leave',    0,  true,  true,  0,  false, NULL, 6),
  ('LWP', 'Leave without pay',  0,  false, false, 0,  false, NULL, 9);

CREATE TABLE hr_holiday (
  facility_id uuid NOT NULL REFERENCES facility(id),
  day         date NOT NULL,
  name        text NOT NULL,
  PRIMARY KEY (facility_id, day)
);

CREATE TABLE hr_leave_allocation (
  id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    uuid NOT NULL REFERENCES app_user(id),
  leave_type text NOT NULL REFERENCES hr_leave_type(code),
  year       int NOT NULL,
  days       numeric(5,1) NOT NULL CHECK (days >= 0),
  created_by uuid NOT NULL REFERENCES app_user(id),
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (user_id, leave_type, year)
);

-- Days added or taken away outside the yearly allowance: compensatory off earned, leave paid out, carried forward, corrections.
CREATE TABLE hr_leave_adjustment (
  id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    uuid NOT NULL REFERENCES app_user(id),
  leave_type text NOT NULL REFERENCES hr_leave_type(code),
  year       int NOT NULL,
  days       numeric(5,1) NOT NULL,
  kind       text NOT NULL CHECK (kind IN ('comp_off','encashment','carry_forward','correction')),
  note       text,
  created_by uuid NOT NULL REFERENCES app_user(id),
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_leave_adjustment_user_idx ON hr_leave_adjustment(user_id, year);

CREATE TABLE hr_leave_request (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id   uuid NOT NULL REFERENCES facility(id),
  user_id       uuid NOT NULL REFERENCES app_user(id),
  leave_type    text NOT NULL REFERENCES hr_leave_type(code),
  from_day      date NOT NULL,
  to_day        date NOT NULL,
  half_day      boolean NOT NULL DEFAULT false,
  days          numeric(5,1) NOT NULL,
  reason        text,
  status        text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','rejected','cancelled')),
  decided_by    uuid REFERENCES app_user(id),
  decided_at    timestamptz,
  decision_note text,
  created_at    timestamptz NOT NULL DEFAULT now(),
  CHECK (to_day >= from_day)
);
CREATE INDEX hr_leave_request_user_idx ON hr_leave_request(user_id, from_day);
CREATE INDEX hr_leave_request_status_idx ON hr_leave_request(facility_id, status);

-- Dates when leave is granted only by the HR office (festival rush, audits, accreditation visits).
CREATE TABLE hr_leave_block (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  from_day    date NOT NULL,
  to_day      date NOT NULL,
  reason      text NOT NULL,
  created_by  uuid NOT NULL REFERENCES app_user(id),
  CHECK (to_day >= from_day)
);

-- ---------------- attendance and shifts ----------------
CREATE TABLE hr_shift_time (
  facility_id uuid NOT NULL REFERENCES facility(id),
  shift       text NOT NULL CHECK (shift IN ('morning','evening','night')),
  starts      time NOT NULL,
  ends        time NOT NULL,
  grace_min   int NOT NULL DEFAULT 10 CHECK (grace_min BETWEEN 0 AND 120),
  PRIMARY KEY (facility_id, shift)
);

CREATE TABLE hr_checkin (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  at          timestamptz NOT NULL DEFAULT now(),
  kind        text NOT NULL CHECK (kind IN ('in','out')),
  created_by  uuid NOT NULL REFERENCES app_user(id)
);
CREATE INDEX hr_checkin_user_idx ON hr_checkin(user_id, at);

-- One row per person per day that has a mark: from check-in, from the HR office, or from an approved correction.
-- Days without a row are worked out from the roster, approved leave and holidays.
CREATE TABLE hr_attendance (
  user_id      uuid NOT NULL REFERENCES app_user(id),
  day          date NOT NULL,
  facility_id  uuid NOT NULL REFERENCES facility(id),
  status       text NOT NULL CHECK (status IN ('present','half_day','absent','on_duty')),
  in_at        timestamptz,
  out_at       timestamptz,
  late_min     int NOT NULL DEFAULT 0,
  worked_min   int NOT NULL DEFAULT 0,
  overtime_min int NOT NULL DEFAULT 0,
  source       text NOT NULL CHECK (source IN ('checkin','manual','request')),
  note         text,
  marked_by    uuid REFERENCES app_user(id),
  updated_at   timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, day)
);
CREATE INDEX hr_attendance_day_idx ON hr_attendance(facility_id, day);

CREATE TABLE hr_attendance_request (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  day         date NOT NULL,
  wanted      text NOT NULL CHECK (wanted IN ('present','half_day','on_duty')),
  reason      text NOT NULL,
  status      text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','rejected')),
  decided_by  uuid REFERENCES app_user(id),
  decided_at  timestamptz,
  created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE hr_shift_request (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  day         date NOT NULL,
  shift       text NOT NULL CHECK (shift IN ('morning','evening','night','on_call','off')),
  reason      text NOT NULL,
  status      text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','rejected')),
  decided_by  uuid REFERENCES app_user(id),
  decided_at  timestamptz,
  created_at  timestamptz NOT NULL DEFAULT now()
);

-- ---------------- claims, advances, travel ----------------
CREATE TABLE hr_expense_type (
  code   text PRIMARY KEY,
  name   text NOT NULL,
  active boolean NOT NULL DEFAULT true,
  sort   int NOT NULL DEFAULT 0
);
INSERT INTO hr_expense_type (code, name, sort) VALUES
  ('travel', 'Travel', 1), ('stay', 'Stay', 2), ('food', 'Food', 3), ('fuel', 'Fuel', 4),
  ('course', 'Course fee', 5), ('phone', 'Phone', 6), ('medical', 'Medical', 7), ('other', 'Other', 9);

CREATE TABLE hr_advance (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  purpose     text NOT NULL,
  amount      bigint NOT NULL CHECK (amount > 0),
  settled     bigint NOT NULL DEFAULT 0 CHECK (settled >= 0),   -- set against claims or recovered from pay
  from_pay    boolean NOT NULL DEFAULT false,                   -- recover what is left from the next salary
  status      text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','rejected','paid','settled')),
  decided_by  uuid REFERENCES app_user(id),
  decided_at  timestamptz,
  paid_at     timestamptz,
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_advance_user_idx ON hr_advance(user_id, status);

CREATE TABLE hr_claim (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id    uuid NOT NULL REFERENCES facility(id),
  claim_no       text NOT NULL,
  user_id        uuid NOT NULL REFERENCES app_user(id),
  purpose        text NOT NULL,
  status         text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','rejected','paid')),
  total          bigint NOT NULL CHECK (total > 0),
  approved_total bigint,
  advance_id     uuid REFERENCES hr_advance(id),
  advance_used   bigint NOT NULL DEFAULT 0,
  pay_via        text CHECK (pay_via IN ('salary','cash','bank')),
  pay_month      text,
  decided_by     uuid REFERENCES app_user(id),
  decided_at     timestamptz,
  decision_note  text,
  paid_at        timestamptz,
  created_at     timestamptz NOT NULL DEFAULT now(),
  UNIQUE (facility_id, claim_no)
);
CREATE INDEX hr_claim_user_idx ON hr_claim(user_id, status);

CREATE TABLE hr_claim_line (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  claim_id    uuid NOT NULL REFERENCES hr_claim(id) ON DELETE CASCADE,
  day         date NOT NULL,
  type_code   text NOT NULL REFERENCES hr_expense_type(code),
  description text,
  amount      bigint NOT NULL CHECK (amount > 0),
  approved    bigint
);

CREATE TABLE hr_travel_request (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  purpose     text NOT NULL,
  place       text NOT NULL,
  from_day    date NOT NULL,
  to_day      date NOT NULL,
  estimate    bigint NOT NULL DEFAULT 0 CHECK (estimate >= 0),
  status      text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','rejected')),
  decided_by  uuid REFERENCES app_user(id),
  decided_at  timestamptz,
  created_at  timestamptz NOT NULL DEFAULT now(),
  CHECK (to_day >= from_day)
);

-- ---------------- hiring ----------------
CREATE TABLE hr_opening (
  id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id     uuid NOT NULL REFERENCES facility(id),
  title           text NOT NULL,
  unit_code       text REFERENCES ring_subdivision(code),
  employment_type text NOT NULL DEFAULT 'full_time' CHECK (employment_type IN ('full_time','part_time','contract','intern','visiting')),
  positions       int NOT NULL DEFAULT 1 CHECK (positions BETWEEN 1 AND 500),
  description     text,
  status          text NOT NULL DEFAULT 'open' CHECK (status IN ('open','on_hold','closed')),
  closes_on       date,
  created_by      uuid NOT NULL REFERENCES app_user(id),
  created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE hr_applicant (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  opening_id  uuid NOT NULL REFERENCES hr_opening(id),
  name        text NOT NULL,
  phone       text,
  email       text,
  source      text NOT NULL DEFAULT 'walk_in' CHECK (source IN ('walk_in','referral','portal','agency','campus','other')),
  referred_by uuid REFERENCES app_user(id),
  stage       text NOT NULL DEFAULT 'applied' CHECK (stage IN ('applied','shortlisted','interview','offered','accepted','joined','rejected','withdrawn')),
  note        text,
  user_id     uuid REFERENCES app_user(id),   -- set when the applicant joins
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_applicant_opening_idx ON hr_applicant(opening_id, stage);

CREATE TABLE hr_interview (
  id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  applicant_id   uuid NOT NULL REFERENCES hr_applicant(id),
  round          text NOT NULL,
  at             timestamptz NOT NULL,
  interviewer_id uuid NOT NULL REFERENCES app_user(id),
  status         text NOT NULL DEFAULT 'planned' CHECK (status IN ('planned','done','cancelled')),
  rating         int CHECK (rating BETWEEN 1 AND 5),
  result         text CHECK (result IN ('pass','hold','fail')),
  feedback       text,
  created_by     uuid NOT NULL REFERENCES app_user(id),
  created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_interview_applicant_idx ON hr_interview(applicant_id);

-- ---------------- pay ----------------
CREATE TABLE hr_pay_component (
  code        text PRIMARY KEY,
  name        text NOT NULL,
  kind        text NOT NULL CHECK (kind IN ('earning','deduction','employer')),
  calc        text NOT NULL CHECK (calc IN ('fixed','pct_basic','pct_gross')),
  value       numeric(14,2) NOT NULL DEFAULT 0 CHECK (value >= 0),  -- paise for 'fixed', percent otherwise
  cap         bigint,
  gross_limit bigint,
  taxable     boolean NOT NULL DEFAULT true,
  active      boolean NOT NULL DEFAULT true,
  sort        int NOT NULL DEFAULT 0,
  note        text,
  CHECK (kind <> 'earning' OR calc <> 'pct_gross')
);
-- EXAMPLE components and rates. Statutory rates and limits change and differ by state: the accounts office
-- must confirm every one (Staff > Payroll > Set-up) before a real payroll is run.
INSERT INTO hr_pay_component (code, name, kind, calc, value, cap, gross_limit, taxable, sort, note) VALUES
  ('HRA',    'House rent allowance',  'earning',   'pct_basic', 40,     NULL,   NULL,    true,  1, 'Example: 40 % of basic'),
  ('CONV',   'Conveyance',            'earning',   'fixed',     160000, NULL,   NULL,    true,  2, 'Example: Rs 1,600 a month'),
  ('SPL',    'Special allowance',     'earning',   'fixed',     0,      NULL,   NULL,    true,  3, 'Set per salary structure'),
  ('PF',     'Provident fund',        'deduction', 'pct_basic', 12,     180000, NULL,    true,  10, 'Example: 12 % of basic, at most Rs 1,800'),
  ('ESI',    'State insurance (ESI)', 'deduction', 'pct_gross', 0.75,   NULL,   2100000, true,  11, 'Example: 0.75 % when gross is Rs 21,000 or less'),
  ('PT',     'Professional tax',      'deduction', 'fixed',     20000,  NULL,   NULL,    true,  12, 'Example: Rs 200 a month; set by each state'),
  ('PF_ER',  'Provident fund (hospital share)', 'employer', 'pct_basic', 12,   180000, NULL,    true, 20, 'Example'),
  ('ESI_ER', 'State insurance (hospital share)', 'employer', 'pct_gross', 3.25, NULL,   2100000, true, 21, 'Example');

CREATE TABLE hr_pay_structure (
  id     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  name   text NOT NULL UNIQUE,
  active boolean NOT NULL DEFAULT true
);
CREATE TABLE hr_pay_structure_line (
  structure_id   uuid NOT NULL REFERENCES hr_pay_structure(id) ON DELETE CASCADE,
  component_code text NOT NULL REFERENCES hr_pay_component(code),
  value          numeric(14,2),   -- overrides the component's own value in this structure
  PRIMARY KEY (structure_id, component_code)
);
-- One ready-made structure so a salary can be set straight away.
WITH s AS (INSERT INTO hr_pay_structure (name) VALUES ('Standard') RETURNING id)
INSERT INTO hr_pay_structure_line (structure_id, component_code)
SELECT s.id, c.code FROM s, hr_pay_component c WHERE c.code <> 'SPL';

-- A person's salary: a structure and a monthly basic from a date. The latest one on or before a month applies.
CREATE TABLE hr_pay_assignment (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id      uuid NOT NULL REFERENCES app_user(id),
  structure_id uuid NOT NULL REFERENCES hr_pay_structure(id),
  basic        bigint NOT NULL CHECK (basic > 0),
  from_day     date NOT NULL,
  created_by   uuid NOT NULL REFERENCES app_user(id),
  created_at   timestamptz NOT NULL DEFAULT now(),
  UNIQUE (user_id, from_day)
);

-- One-off pay lines for a month: bonus, incentive, arrears, a deduction.
CREATE TABLE hr_pay_extra (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  user_id     uuid NOT NULL REFERENCES app_user(id),
  month       text NOT NULL CHECK (month ~ '^\d{4}-\d{2}$'),
  label       text NOT NULL,
  kind        text NOT NULL CHECK (kind IN ('earning','deduction')),
  amount      bigint NOT NULL CHECK (amount > 0),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_pay_extra_month_idx ON hr_pay_extra(facility_id, month);

-- Income-tax bands for a financial year ("2026-27"), and what each person declares as exempt for that year.
CREATE TABLE hr_tax_slab (
  fy          text NOT NULL,
  from_amount bigint NOT NULL CHECK (from_amount >= 0),
  to_amount   bigint,
  rate        numeric(5,2) NOT NULL CHECK (rate BETWEEN 0 AND 100),
  PRIMARY KEY (fy, from_amount)
);
CREATE TABLE hr_tax_declaration (
  user_id     uuid NOT NULL REFERENCES app_user(id),
  fy          text NOT NULL,
  amount      bigint NOT NULL CHECK (amount >= 0),
  note        text,
  verified_by uuid REFERENCES app_user(id),
  verified_at timestamptz,
  updated_at  timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, fy)
);

-- Per-hospital settings as JSON: 'payroll' = { deductTax, standardDeduction, cessPct, overtimeTimes,
-- gratuityMinYears, gratuityDaysPerYear }.
CREATE TABLE hr_setting (
  facility_id uuid NOT NULL REFERENCES facility(id),
  key         text NOT NULL,
  value       jsonb NOT NULL,
  PRIMARY KEY (facility_id, key)
);

CREATE TABLE hr_payroll_run (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  month       text NOT NULL CHECK (month ~ '^\d{4}-\d{2}$'),
  status      text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','approved','paid')),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  approved_by uuid REFERENCES app_user(id),
  approved_at timestamptz,
  paid_at     timestamptz,
  UNIQUE (facility_id, month)
);

CREATE TABLE hr_payslip (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  run_id      uuid NOT NULL REFERENCES hr_payroll_run(id) ON DELETE CASCADE,
  user_id     uuid NOT NULL REFERENCES app_user(id),
  month       text NOT NULL,
  month_days  numeric(4,1) NOT NULL,
  paid_days   numeric(4,1) NOT NULL,
  unpaid_days numeric(4,1) NOT NULL,
  basic       bigint NOT NULL,
  gross       bigint NOT NULL,
  deductions  bigint NOT NULL,
  employer    bigint NOT NULL,
  net         bigint NOT NULL,
  lines       jsonb NOT NULL,
  notes       jsonb NOT NULL DEFAULT '[]',
  UNIQUE (run_id, user_id)
);
CREATE INDEX hr_payslip_user_idx ON hr_payslip(user_id, month);

-- What is owed to (or by) a person who leaves: last pay, unused leave, gratuity, advances.
CREATE TABLE hr_settlement (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id     uuid NOT NULL UNIQUE REFERENCES app_user(id),
  facility_id uuid NOT NULL REFERENCES facility(id),
  last_day    date NOT NULL,
  lines       jsonb NOT NULL,
  net         bigint NOT NULL,
  status      text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','approved','paid')),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  approved_by uuid REFERENCES app_user(id),
  paid_at     timestamptz
);

-- An offer to an applicant. Accepting it and pressing "Joined" creates the staff record, salary and joining checklist.
CREATE TABLE hr_offer (
  id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  applicant_id    uuid NOT NULL UNIQUE REFERENCES hr_applicant(id),
  designation     text NOT NULL,
  monthly_basic   bigint NOT NULL CHECK (monthly_basic > 0),
  structure_id    uuid REFERENCES hr_pay_structure(id),
  join_on         date NOT NULL,
  terms           text,
  status          text NOT NULL DEFAULT 'sent' CHECK (status IN ('sent','accepted','declined','withdrawn')),
  created_by      uuid NOT NULL REFERENCES app_user(id),
  created_at      timestamptz NOT NULL DEFAULT now(),
  decided_at      timestamptz
);

-- ---------------- appraisal ----------------
CREATE TABLE hr_cycle (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  name        text NOT NULL,
  from_day    date NOT NULL,
  to_day      date NOT NULL,
  status      text NOT NULL DEFAULT 'open' CHECK (status IN ('open','closed')),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now(),
  UNIQUE (facility_id, name),
  CHECK (to_day >= from_day)
);

CREATE TABLE hr_goal (
  id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  cycle_id      uuid NOT NULL REFERENCES hr_cycle(id),
  user_id       uuid NOT NULL REFERENCES app_user(id),
  title         text NOT NULL,
  area          text,                                  -- key result area the goal belongs to
  weight        numeric(5,1) NOT NULL DEFAULT 0 CHECK (weight BETWEEN 0 AND 100),
  progress      int NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100),
  self_score    numeric(3,1) CHECK (self_score BETWEEN 0 AND 5),
  manager_score numeric(3,1) CHECK (manager_score BETWEEN 0 AND 5),
  created_by    uuid NOT NULL REFERENCES app_user(id),
  created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX hr_goal_user_idx ON hr_goal(cycle_id, user_id);

CREATE TABLE hr_appraisal (
  cycle_id        uuid NOT NULL REFERENCES hr_cycle(id),
  user_id         uuid NOT NULL REFERENCES app_user(id),
  self_comment    text,
  manager_comment text,
  final_score     numeric(4,2),
  status          text NOT NULL DEFAULT 'open' CHECK (status IN ('open','self_done','reviewed')),
  reviewed_by     uuid REFERENCES app_user(id),
  reviewed_at     timestamptz,
  PRIMARY KEY (cycle_id, user_id)
);

CREATE TABLE hr_feedback (
  id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  about_id   uuid NOT NULL REFERENCES app_user(id),
  by_id      uuid NOT NULL REFERENCES app_user(id),
  cycle_id   uuid REFERENCES hr_cycle(id),
  rating     int NOT NULL CHECK (rating BETWEEN 1 AND 5),
  comment    text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK (about_id <> by_id)
);
CREATE INDEX hr_feedback_about_idx ON hr_feedback(about_id);

-- ---------------- training ----------------
CREATE TABLE hr_training (
  id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  facility_id uuid NOT NULL REFERENCES facility(id),
  title       text NOT NULL,
  kind        text NOT NULL DEFAULT 'skill' CHECK (kind IN ('induction','mandatory','cme','skill','drill','other')),
  trainer     text,
  starts_at   timestamptz NOT NULL,
  hours       numeric(4,1) NOT NULL DEFAULT 1 CHECK (hours > 0 AND hours <= 200),
  place       text,
  status      text NOT NULL DEFAULT 'planned' CHECK (status IN ('planned','done','cancelled')),
  created_by  uuid NOT NULL REFERENCES app_user(id),
  created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE hr_training_attendee (
  training_id uuid NOT NULL REFERENCES hr_training(id) ON DELETE CASCADE,
  user_id     uuid NOT NULL REFERENCES app_user(id),
  status      text NOT NULL DEFAULT 'invited' CHECK (status IN ('invited','attended','absent')),
  result      text CHECK (result IN ('pass','fail')),
  score       numeric(5,1),
  rating      int CHECK (rating BETWEEN 1 AND 5),   -- the attendee's own rating of the session
  comment     text,
  PRIMARY KEY (training_id, user_id)
);

-- People a payroll run could not pay (no salary set), kept with the run so the list stays visible.
ALTER TABLE hr_payroll_run ADD COLUMN notes jsonb NOT NULL DEFAULT '[]';
