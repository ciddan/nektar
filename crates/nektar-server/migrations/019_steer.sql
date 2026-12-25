-- Version 19: a queued message can steer the reply being written: with `steer`, the turn takes it
-- up between its tool calls rather than leaving it until the reply ends. Those queued before
-- wait, as they were written to.
ALTER TABLE queued ADD COLUMN steer INTEGER NOT NULL DEFAULT 0;
