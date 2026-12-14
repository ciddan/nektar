-- Version 10: projects, folders the user puts conversations in, in the order the user gives them.
-- A conversation is in one project or none. Deleting a project deletes its conversations first,
-- so the reference has no ON DELETE action: a project still holding one can't go by mistake.
CREATE TABLE projects (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL,
    position INTEGER NOT NULL, created INTEGER NOT NULL
);
ALTER TABLE conversations ADD COLUMN project_id TEXT REFERENCES projects(id);
CREATE INDEX conversations_project ON conversations(project_id);
