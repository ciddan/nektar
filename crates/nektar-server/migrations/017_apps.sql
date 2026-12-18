-- Version 17: other apps, such as Loom, and the skills offered to them. An app proves who it is
-- with its key, which Nektar makes and shows once: kept here only as its SHA-256 (`key_hash`,
-- hex) and its last four characters (`key_hint`), to tell keys apart. `last_used`: when a
-- request last brought the key, in ms, written at most once a minute; NULL: never.
CREATE TABLE apps (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    key_hash TEXT NOT NULL UNIQUE,
    key_hint TEXT NOT NULL,
    created INTEGER NOT NULL,
    last_used INTEGER
);
-- The skills each app may see and run under /apps. Like a skill's shortcut, this is the user's
-- own: a skill's export leaves it out. A skill's rows go with the skill; an app's with the app.
CREATE TABLE skill_apps (
    skill_id TEXT NOT NULL,
    app_id TEXT NOT NULL REFERENCES apps (id) ON DELETE CASCADE,
    PRIMARY KEY (skill_id, app_id)
);
