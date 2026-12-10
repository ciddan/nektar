-- Version 3: a conversation is a tree, so a message can be edited, sent again or answered again
-- beside the old one. Each message names its parent, and the conversation the last message of the
-- branch it shows. A message that was at position n becomes `mn`, the child of `m(n-1)`.
ALTER TABLE message_attachments RENAME TO message_attachments_v2;
ALTER TABLE messages RENAME TO messages_v2;
CREATE TABLE messages (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    id TEXT NOT NULL, parent_id TEXT, created INTEGER NOT NULL,
    role TEXT NOT NULL, content TEXT NOT NULL, body TEXT NOT NULL,
    PRIMARY KEY (conversation_id, id)
);
CREATE INDEX messages_parent ON messages(conversation_id, parent_id);
CREATE TABLE message_attachments (
    conversation_id TEXT NOT NULL, message_id TEXT NOT NULL,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    PRIMARY KEY (conversation_id, message_id, hash),
    FOREIGN KEY (conversation_id, message_id) REFERENCES messages(conversation_id, id) ON DELETE CASCADE
);
INSERT INTO messages (conversation_id, id, parent_id, created, role, content, body)
    SELECT m.conversation_id, 'm' || m.position,
           CASE WHEN m.position = 0 THEN NULL ELSE 'm' || (m.position - 1) END,
           c.created + m.position, m.role, m.content, m.body
    FROM messages_v2 AS m JOIN conversations AS c ON c.id = m.conversation_id;
INSERT INTO message_attachments (conversation_id, message_id, hash)
    SELECT conversation_id, 'm' || position, hash FROM message_attachments_v2;
ALTER TABLE conversations ADD COLUMN leaf_id TEXT;
UPDATE conversations SET leaf_id =
    (SELECT 'm' || MAX(position) FROM messages_v2 WHERE conversation_id = conversations.id);
DROP TABLE message_attachments_v2;
DROP TABLE messages_v2;
CREATE INDEX message_attachments_hash ON message_attachments(hash);
