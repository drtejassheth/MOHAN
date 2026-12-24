-- Real-hospital use. The demonstration hospital is marked, so that password-free sign-in can only ever open it;
-- an account can be told to choose a new password at its next sign-in.
ALTER TABLE organization ADD COLUMN is_demo boolean NOT NULL DEFAULT false;
UPDATE organization SET is_demo = true WHERE code = 'MOHAN-DEMO';

ALTER TABLE app_user ADD COLUMN must_change_password boolean NOT NULL DEFAULT false;
ALTER TABLE app_user ADD COLUMN password_changed_at timestamptz;

-- Small switches for the whole installation. 'demo_open': once a real hospital is set up, the demonstration
-- hospital is closed unless the owner opens it again for training.
CREATE TABLE system_setting (
  key        text PRIMARY KEY,
  value      jsonb NOT NULL,
  updated_at timestamptz NOT NULL DEFAULT now(),
  updated_by uuid REFERENCES app_user(id)
);
