-- kron.sqlite migration 10: whether the user has been told what career facts
-- are: once they've closed the note on the Career facts page saying so.
-- Synced, as resume_lines_explained is.
ALTER TABLE settings ADD COLUMN facts_explained INTEGER NOT NULL DEFAULT 0
    CHECK (facts_explained IN (0, 1));
