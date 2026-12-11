-- Version 5: files a skill carries, in the order the user added them, each with the user's
-- description of it. The bytes are attachments, kept by hash; skill_files names them, so the
-- sweep of unused attachments keeps them while a skill has them. Names are unique in a skill,
-- case ignored.
CREATE TABLE skill_files (
    skill_id TEXT NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE,
    hash TEXT NOT NULL REFERENCES attachments(hash),
    mime TEXT NOT NULL,
    description TEXT NOT NULL,
    PRIMARY KEY (skill_id, name)
);
CREATE INDEX skill_files_hash ON skill_files(hash);
