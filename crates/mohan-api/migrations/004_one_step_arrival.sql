-- Med1a one-step arrival: facts captured once at the door are kept on the episode so later
-- screens (burns, trauma, fluids) start pre-filled instead of asking again.
ALTER TABLE ed_episode
  ADD COLUMN weight_kg numeric(6,2) CHECK (weight_kg > 0 AND weight_kg <= 400),
  ADD COLUMN weight_is_estimate boolean NOT NULL DEFAULT true,
  ADD COLUMN mlc_reason text;
