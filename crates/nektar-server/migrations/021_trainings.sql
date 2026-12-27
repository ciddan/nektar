-- Version 21: the LoRAs to train, in the order asked for, on whichever pod there is.
--
-- `name` is AI Toolkit's name for it, and of its files: no two are the same, as AI Toolkit goes on
-- with an earlier training when it finds one. `state`: waiting (for a pod), sending (its set, to
-- `pod`), queued (there), training, done, failed or stopped. `config` is AI Toolkit's, as JSON, but
-- for its name and the folder of its set, which the pod decides. The set itself is in the data
-- folder, trainings/<id>/set.zip. `model`: its base model's Hugging Face repository. `job`: AI
-- Toolkit's id for it on the pod. `info`: what AI Toolkit last said of it. `changed`: when it last
-- got anywhere. `stop`: the user wants it stopped. `why` and `log` say how it ended, the log by its
-- end. Times are in ms.
CREATE TABLE trainings (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    state TEXT NOT NULL,
    config TEXT NOT NULL,
    model TEXT,
    pictures INTEGER NOT NULL,
    excluded INTEGER NOT NULL,
    steps INTEGER NOT NULL,
    step INTEGER NOT NULL DEFAULT 0,
    info TEXT NOT NULL DEFAULT '',
    pod TEXT REFERENCES pods (name),
    job TEXT,
    created INTEGER NOT NULL,
    started INTEGER,
    changed INTEGER,
    ended INTEGER,
    stop INTEGER NOT NULL DEFAULT 0,
    why TEXT,
    log TEXT
);
-- The model a pod must have downloaded to be ready is the first training's, not the approval's.
ALTER TABLE rentals DROP COLUMN model;
