-- Version 13: changes the model proposes to the user's documents, made only when the user
-- approves them (docs/documents.md, "Proposals"); and the two fields of a skill that let it
-- describe a type of document.
--
-- A skill may describe one type of document (`document_type`): with it loaded, the model may
-- propose documents of that type. A skill `manual` isn't offered to the model: only the user
-- chooses it, for a message.
ALTER TABLE skills ADD COLUMN document_type TEXT;
ALTER TABLE skills ADD COLUMN manual INTEGER NOT NULL DEFAULT 0;

-- A proposal holds the document as it would be: its JSON and its files, whole. `base_version`
-- is the version it was made from, none for a new document; approving it once that version is
-- no longer the one in use makes the same changes to the one that is, where they don't clash.
CREATE TABLE proposals (
    id TEXT PRIMARY KEY,
    document_type TEXT NOT NULL,
    topic TEXT NOT NULL,
    -- the document it changes, none for a new one
    document_id TEXT,
    base_version INTEGER,
    body TEXT NOT NULL,
    why TEXT NOT NULL DEFAULT '',
    -- the reply that proposed it, and its step there
    conversation TEXT NOT NULL,
    message TEXT NOT NULL,
    step INTEGER NOT NULL,
    -- pending, approved, rejected or superseded (by a later proposal of the same document)
    state TEXT NOT NULL,
    -- approved: the version it made, and whether the user edited it first
    version INTEGER,
    edited INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL,
    settled INTEGER
);
CREATE INDEX proposals_state ON proposals(state, created);

-- A pending proposal's files, all the files the document would carry; gone once it is settled.
CREATE TABLE proposal_files (
    proposal_id TEXT NOT NULL REFERENCES proposals(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    mime TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (proposal_id, name)
);
CREATE INDEX proposal_files_hash ON proposal_files(hash);

-- the proposal a version came from: none for the user's own edit
ALTER TABLE document_versions ADD COLUMN proposal TEXT;
