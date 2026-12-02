SET LOCAL lock_timeout = '5s';

-- Segments: a segment with a usage rule is tracked, its members kept by the membership worker.
ALTER TABLE segment
    ADD COLUMN tracked BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN refreshed_at TIMESTAMP;

CREATE TABLE segment_member (
    segment_id  UUID      NOT NULL REFERENCES segment (id) ON DELETE CASCADE,
    tenant_id   UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id UUID      NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    entered_at  TIMESTAMP NOT NULL DEFAULT now(),
    left_at     TIMESTAMP,
    PRIMARY KEY (segment_id, customer_id)
);

CREATE INDEX idx_segment_member_current ON segment_member (segment_id) WHERE left_at IS NULL;
CREATE INDEX idx_segment_member_customer ON segment_member (tenant_id, customer_id);

-- Usage rules now carry their window: the 90 days the Segments page counted over, so counts
-- don't move.
UPDATE segment
SET tracked = TRUE,
    definition = definition || '{"window_days": 90}'::jsonb
WHERE jsonb_path_exists(definition, '$.**.metric')
   OR jsonb_path_exists(definition, '$.**.inactive')
   OR jsonb_path_exists(definition, '$.**.delta');
