-- Version 12: documents the user keeps, and the model reads while it answers (docs/documents.md).
-- A document is a JSON object, filed under a type (character_bible, recipe) and a topic (its
-- subject: a name, a title), which together name it. The store knows nothing of what a type
-- holds: two keys of the JSON are read by convention, `aliases` and `anchors`.
--
-- Every saved version is kept: `version` is the one in use. A version's files are its own rows,
-- so restoring an old version brings back the files it had; the bytes are attachments, kept by
-- hash, and the sweep of unused attachments keeps them while any version names them.
CREATE TABLE documents (
    id TEXT PRIMARY KEY,
    document_type TEXT NOT NULL,
    topic TEXT NOT NULL COLLATE NOCASE,
    version INTEGER NOT NULL,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    UNIQUE (document_type, topic)
);

CREATE TABLE document_versions (
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    body TEXT NOT NULL,
    saved INTEGER NOT NULL,
    PRIMARY KEY (document_id, version)
);

CREATE TABLE document_files (
    document_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    position INTEGER NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    mime TEXT NOT NULL,
    description TEXT NOT NULL,
    PRIMARY KEY (document_id, version, name),
    FOREIGN KEY (document_id, version)
        REFERENCES document_versions(document_id, version) ON DELETE CASCADE
);
CREATE INDEX document_files_hash ON document_files(hash);

-- What a search reads of each document's version in use: its topic, its aliases, and every
-- string in its JSON. Written again with each save.
CREATE VIRTUAL TABLE documents_text USING fts5(
    document_id UNINDEXED,
    topic,
    aliases,
    body,
    tokenize = 'unicode61 remove_diacritics 2'
);
