SET LOCAL lock_timeout = '5s';

-- Pages the journal export through an entry's lines.
CREATE INDEX IF NOT EXISTS journal_line_entry_id_idx ON journal_line (entry_id, id);
