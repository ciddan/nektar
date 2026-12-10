-- Version 1: conversations, their messages and pictures, prompts and the page's settings.
CREATE TABLE conversations (
    id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, created INTEGER NOT NULL,
    updated INTEGER NOT NULL, prompt_id TEXT
);
CREATE INDEX conversations_updated ON conversations(updated DESC, id);
CREATE TABLE messages (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL, body TEXT NOT NULL,
    PRIMARY KEY (conversation_id, position)
);
CREATE TABLE attachments (hash TEXT PRIMARY KEY NOT NULL, mime TEXT NOT NULL, bytes INTEGER NOT NULL);
CREATE TABLE message_attachments (
    conversation_id TEXT NOT NULL, position INTEGER NOT NULL,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    PRIMARY KEY (conversation_id, position, hash),
    FOREIGN KEY (conversation_id, position) REFERENCES messages(conversation_id, position) ON DELETE CASCADE
);
CREATE INDEX message_attachments_hash ON message_attachments(hash);
CREATE TABLE attachment_deletions (hash TEXT PRIMARY KEY NOT NULL);
CREATE TABLE prompts (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, text TEXT NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
