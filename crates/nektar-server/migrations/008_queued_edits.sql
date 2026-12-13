-- Version 8: a queued message can be an edit, sent as a new version of an earlier question:
-- `edits_id` names that question, and the edit goes beside it, under its parent. NULL: a message
-- that goes at the end of its branch.
ALTER TABLE queued ADD COLUMN edits_id TEXT;
