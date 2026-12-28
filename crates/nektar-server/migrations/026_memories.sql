-- What the model keeps between chats (store/memories.rs): a line it always sees, and details it
-- reads when it needs them.
CREATE TABLE memories (
    -- the model sees it as m12; AUTOINCREMENT, so a number is never used twice
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- the project it applies in, and those inside it; NULL: everywhere
    project_id TEXT REFERENCES projects(id),
    line TEXT NOT NULL,
    details TEXT NOT NULL DEFAULT '',
    -- the chat and the reply it came from; NULL for one the user wrote. The chat may go
    conversation TEXT,
    message TEXT,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    -- when it was removed; NULL while it is in use
    removed INTEGER
);
CREATE INDEX memories_project ON memories(project_id);

-- What the model did to them, or asked to (store/memory_changes.rs): for Undo, and for those that
-- wait for the user.
CREATE TABLE memory_changes (
    id TEXT PRIMARY KEY,
    -- NULL for a new memory not saved yet
    memory INTEGER REFERENCES memories(id) ON DELETE CASCADE,
    -- add, update, forget
    action TEXT NOT NULL,
    -- the memory as it was, as JSON; NULL for one added
    before TEXT,
    -- as it became, or would; NULL for one forgotten
    after TEXT,
    -- made, undone, pending, approved, discarded
    state TEXT NOT NULL,
    conversation TEXT NOT NULL,
    message TEXT NOT NULL,
    created INTEGER NOT NULL,
    settled INTEGER
);
CREATE INDEX memory_changes_state ON memory_changes(state, created);
CREATE INDEX memory_changes_memory ON memory_changes(memory);
CREATE INDEX memory_changes_conversation ON memory_changes(conversation);

-- The lines a chat was given, word for word, by the message its requests begin at
-- (store/memory_snapshots.rs).
CREATE TABLE memory_snapshots (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    message TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (conversation_id, message)
);

-- For searching those in use: a row's rowid is its memory's id.
CREATE VIRTUAL TABLE memories_text USING fts5(
    line, details, tokenize = 'unicode61 remove_diacritics 2'
);

-- The chat is given memories and may save them; NULL: it is.
ALTER TABLE conversations ADD COLUMN memories INTEGER;

-- Something it held was read from outside (a web page, a repository), though the message that
-- read it is gone from it: deleted, or left behind by a fork that kept its summary.
ALTER TABLE conversations ADD COLUMN outside INTEGER NOT NULL DEFAULT 0;
