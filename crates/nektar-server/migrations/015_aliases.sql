-- Version 15: shortcuts. A skill, or an item of the message box's + menu (`menu:web` and the
-- rest), may have a short name the user types after / in the message box to choose it. `target`
-- is the skill's id or the item's; `alias` is in lower case, one per target and none twice.
-- NULL: none, as a + menu item whose shortcut the user cleared has. A skill's row goes with it.
CREATE TABLE aliases (
    target TEXT PRIMARY KEY NOT NULL,
    alias TEXT UNIQUE
);
-- the + menu's items, with the shortcuts they start with
INSERT INTO aliases (target, alias) VALUES
    ('menu:web', 'web'),
    ('menu:image', 'image'),
    ('menu:document', 'doc');
