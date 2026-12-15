-- Version 14: the bin. A chat deleted from the list goes to the bin first (`binned`, when, in
-- milliseconds; NULL for a chat in the list), and only from there, emptied or after the days
-- Settings give, for good. A binned chat is in no project: `binned_from` names the one it was in,
-- with no reference, as that project may be deleted while the chat waits; restored, it goes back
-- there when the project is still there, else to the loose chats.
ALTER TABLE conversations ADD COLUMN binned INTEGER;
ALTER TABLE conversations ADD COLUMN binned_from TEXT;
CREATE INDEX conversations_binned ON conversations(binned);
