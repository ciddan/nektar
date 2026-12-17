-- Version 16: reply suggestions. A system prompt may have the model suggest what the user could
-- send next, after each reply it finishes: `suggest` is 1 then. `suggest_prompt` steers the
-- suggestions; empty: Nektar's own (turns/suggest.rs).
ALTER TABLE prompts ADD COLUMN suggest INTEGER NOT NULL DEFAULT 0;
ALTER TABLE prompts ADD COLUMN suggest_prompt TEXT NOT NULL DEFAULT '';
