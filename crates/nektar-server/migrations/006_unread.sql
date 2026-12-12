-- Version 6: a conversation something happened in while no one looked: Nektar's look at a picture
-- it made in the background, or the note that the picture is done. Cleared when a page opens it.
ALTER TABLE conversations ADD COLUMN unread INTEGER NOT NULL DEFAULT 0;
