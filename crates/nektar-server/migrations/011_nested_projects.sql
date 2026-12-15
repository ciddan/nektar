-- Version 11: a project can be inside another, at most three levels deep (the store checks the
-- depth and that no project ends up inside itself). A project with no parent is at the top, as
-- every project before this version was. Deleting a project deletes what is inside it first, so
-- the reference has no ON DELETE action.
ALTER TABLE projects ADD COLUMN parent_id TEXT REFERENCES projects(id);
CREATE INDEX projects_parent ON projects(parent_id);
