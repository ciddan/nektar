-- Version 2: the skills a model may load when one fits.
CREATE TABLE skills (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, description TEXT NOT NULL,
    text TEXT NOT NULL, updated INTEGER NOT NULL
);
