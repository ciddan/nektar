-- Version 22: trainings asked for in a chat, and what the chat is told of them.
--
-- An ask is one call of train_loras: `message` is the reply that made it, `step` its step there, and
-- `settings` what that reply was written with, as JSON, which the replies to its notes are written
-- with too. `settled`: when the user approved it (`approved` 1) or didn't (0); NULL: not yet, or it
-- needed no approval. A training waiting for that has the state `asked`, which no pod is given.
CREATE TABLE training_asks (
    id TEXT PRIMARY KEY NOT NULL,
    conversation TEXT NOT NULL,
    message TEXT NOT NULL,
    step INTEGER NOT NULL,
    settings TEXT NOT NULL,
    created INTEGER NOT NULL,
    settled INTEGER,
    approved INTEGER
);
ALTER TABLE trainings ADD COLUMN ask TEXT REFERENCES training_asks (id);
CREATE INDEX trainings_ask ON trainings (ask);
-- Notes for the chats, each once: `key` names what happened and to whom. A note is written here
-- when it happens and put in the chat, `posted`, once no reply is being written. `note` is JSON.
-- One with no note was told another way.
CREATE TABLE training_notes (
    key TEXT PRIMARY KEY NOT NULL,
    ask TEXT NOT NULL REFERENCES training_asks (id),
    note TEXT,
    created INTEGER NOT NULL,
    posted INTEGER
);
