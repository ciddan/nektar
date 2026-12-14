-- How much a conversation's model reasons (reasoning::Effort's names); NULL: the default in
-- Settings, for conversations from before there were levels.
ALTER TABLE conversations ADD COLUMN reasoning TEXT;
