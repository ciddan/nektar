-- Version 4: a draft per conversation, the message being written in it, kept until it is sent.
-- `new` is the draft of the new chat, which has no conversation yet. `body` is the draft as JSON;
-- draft_attachments names the pictures in it, so the sweep of unused pictures keeps them.
CREATE TABLE drafts (
    conversation_id TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    updated INTEGER NOT NULL
);
CREATE TABLE draft_attachments (
    conversation_id TEXT NOT NULL REFERENCES drafts(conversation_id) ON DELETE CASCADE,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    PRIMARY KEY (conversation_id, hash)
);
CREATE INDEX draft_attachments_hash ON draft_attachments(hash);
