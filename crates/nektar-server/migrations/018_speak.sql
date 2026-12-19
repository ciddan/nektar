-- Whether a conversation's replies are read aloud as they're written (speech/session.rs); NULL:
-- not, as for conversations from before speech.
ALTER TABLE conversations ADD COLUMN speak INTEGER;
