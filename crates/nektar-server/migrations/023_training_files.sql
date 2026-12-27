-- Version 23: what the trainings made, fetched from their pods.
--
-- A file is here once it is whole in the data folder, at trainings/<training>/run-<run>/<name>, by
-- the name AI Toolkit gave it. `kind`: lora (a checkpoint), sample (a picture made with one) or
-- optimizer. `step`: the step it is of; a sample of step 0 was made before the training. `deleted`:
-- when the user deleted it, which keeps it from being fetched again.
CREATE TABLE training_files (
    training TEXT NOT NULL REFERENCES trainings (id),
    run INTEGER NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    step INTEGER NOT NULL,
    size INTEGER NOT NULL,
    fetched INTEGER NOT NULL,
    deleted INTEGER,
    PRIMARY KEY (training, run, name)
);
-- `run`: a training cut off by the end of its pod starts anew on the next, and its files with it.
-- `files`: '' while its pod may have some that aren't here, then home, or lost when the pod went
-- with some of them. `keep_optimizer`: optimizer.pt is fetched too.
ALTER TABLE trainings ADD COLUMN run INTEGER NOT NULL DEFAULT 1;
ALTER TABLE trainings ADD COLUMN files TEXT NOT NULL DEFAULT '';
ALTER TABLE trainings ADD COLUMN keep_optimizer INTEGER NOT NULL DEFAULT 0;
UPDATE trainings SET files = CASE WHEN step > 0 THEN 'lost' ELSE 'home' END
    WHERE job IS NOT NULL AND state IN ('done', 'failed', 'stopped')
        AND pod IN (SELECT name FROM pods WHERE state = 'gone');
-- A stopped pod costs no GPU, and keeps its volume disk. `stopped`: since when it is, in ms, and
-- `stopped_ms`: for how long it was before. `restarted`: when it was last started again, and
-- `starts`: how often, since the user last asked for it. `leave_files`: the user wants it ended
-- without what is still on it.
ALTER TABLE pods ADD COLUMN stopped INTEGER;
ALTER TABLE pods ADD COLUMN stopped_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE pods ADD COLUMN restarted INTEGER;
ALTER TABLE pods ADD COLUMN starts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE pods ADD COLUMN leave_files INTEGER NOT NULL DEFAULT 0;
