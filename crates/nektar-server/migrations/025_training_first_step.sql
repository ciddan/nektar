-- Version 25: how fast a training is, told apart from how long it took to begin.
--
-- `first_at` and `first_step`: when a training was first seen past step 0 in this run, and at which
-- step. What came before is loading: the model, and for a pod's first training its download. None
-- for those trained before this version, whose speed has the loading in it.
ALTER TABLE trainings ADD COLUMN first_at INTEGER;
ALTER TABLE trainings ADD COLUMN first_step INTEGER;
