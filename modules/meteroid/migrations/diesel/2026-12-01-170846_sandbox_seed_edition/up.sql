SET LOCAL lock_timeout = '5s';

-- The template a sandbox was seeded from and its version, so a newer default edition can be
-- offered in its place. Sandboxes seeded before these columns read as an older edition.
ALTER TABLE sandbox_seed
    ADD COLUMN template         TEXT,
    ADD COLUMN template_version INT;
