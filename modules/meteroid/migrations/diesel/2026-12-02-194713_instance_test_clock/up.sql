SET LOCAL lock_timeout = '5s';

-- The test clock of an instance licensed for one: how far billing's present runs ahead of the
-- wall clock, and the instant an advance in progress is taking it to.
ALTER TABLE instance_license
    ADD COLUMN IF NOT EXISTS clock_offset_micros BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS clock_advancing_to TIMESTAMP;
