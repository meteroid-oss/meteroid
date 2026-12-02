UPDATE segment SET definition = definition - 'window_days';
DROP TABLE segment_member;
ALTER TABLE segment
    DROP COLUMN refreshed_at,
    DROP COLUMN tracked;
