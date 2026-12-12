-- Version 7: messages queued while Nektar answers, each to be sent after `after_id`, the message
-- it follows on its branch (NULL: a chat's first message). The server sends them one at a time,
-- oldest first; `held` keeps a branch's queue waiting after its reply was stopped or failed, and
-- `ahead`, when the user asked to send one now, puts it first. `body` is the message as JSON, with
-- its chosen skill and the settings it is written with; queued_attachments names its pictures, so
-- the sweep of unused pictures keeps them.
CREATE TABLE queued (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    after_id TEXT,
    created INTEGER NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    ahead INTEGER NOT NULL DEFAULT 0,
    body TEXT NOT NULL
);
CREATE INDEX queued_conversation ON queued(conversation_id);
CREATE TABLE queued_attachments (
    queued_id TEXT NOT NULL REFERENCES queued(id) ON DELETE CASCADE,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    PRIMARY KEY (queued_id, hash)
);
CREATE INDEX queued_attachments_hash ON queued_attachments(hash);
