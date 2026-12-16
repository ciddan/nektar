#!/usr/bin/env python3
"""Writes web/src/lib/emoji-data.ts: the emoji the message box's picker offers, by shortcode.

    python3 -I web/scripts/emoji-data.py SHORTCODES.json GTK-EMOJI.data EMOJI-DATA.txt \
        > web/src/lib/emoji-data.ts

SHORTCODES.json: `{"smile": "😄", ...}`, GitHub's gemoji names, as VS Code's git extension keeps
them (resources/emojis.json). Names that only cut another short ("rocke" for "rocket") are left
out.

GTK-EMOJI.data: GTK 3's list of emoji, in Unicode's order with CLDR's names, from its library:
`gresource extract /usr/lib64/libgtk-3.so.0 /org/gtk/libgtk/emoji/en.data`. It gives each emoji
its name and the order the picker lists them in; one it doesn't have comes after, with its
shortcode for a name. Reading it needs PyGObject.

EMOJI-DATA.txt: Unicode's emoji properties (/usr/share/unicode/ucd/emoji/emoji-data.txt). A
character shown as text unless asked otherwise gets U+FE0F after it, so it is drawn as an emoji:
"❤" becomes "❤️".
"""

import json
import sys

from gi.repository import GLib

VS16 = "\ufe0f"
# the five skin tones, which follow the character they change in place of a U+FE0F
SKIN_TONES = {chr(c) for c in range(0x1F3FB, 0x1F400)}


def gtk_emoji(path):
    """Each emoji GTK lists, without its variation selectors, by its place and its name."""
    data = open(path, "rb").read()
    variant = GLib.Variant.new_from_bytes(GLib.VariantType("a(auss)"), GLib.Bytes.new(data), False)
    found = {}
    for place, (codes, name, _) in enumerate(variant.unpack()):
        # a 0 stands for a skin tone, which the picker doesn't offer
        key = "".join(chr(c) for c in codes if c).replace(VS16, "")
        found.setdefault(key, (place, name, "".join(chr(c) for c in codes if c)))
    return found


def text_by_default(path):
    """The emoji characters drawn as text unless a U+FE0F follows: Emoji without
    Emoji_Presentation."""
    emoji, presentation = set(), set()
    for line in open(path, encoding="utf-8"):
        fields = line.split("#", 1)[0].split(";")
        if len(fields) != 2:
            continue
        first, _, last = fields[0].strip().partition("..")
        codes = range(int(first, 16), int(last or first, 16) + 1)
        prop = fields[1].strip()
        if prop == "Emoji":
            emoji.update(codes)
        elif prop == "Emoji_Presentation":
            presentation.update(codes)
    return {chr(c) for c in emoji - presentation}


def as_emoji(sequence, text_chars):
    """The sequence with U+FE0F after each character that would otherwise be drawn as text."""
    shown = ""
    for i, c in enumerate(sequence):
        shown += c
        following = sequence[i + 1 : i + 2]
        if c in text_chars and following != VS16 and following not in SKIN_TONES:
            shown += VS16
    return shown


def main(shortcodes_path, gtk_path, emoji_data_path):
    shortcodes = json.load(open(shortcodes_path, encoding="utf-8"))
    cut_short = {
        name
        for name in shortcodes
        if any(
            len(other) == len(name) + 1
            and other.startswith(name)
            and shortcodes[other] == shortcodes[name]
            for other in shortcodes
        )
    }
    gtk = gtk_emoji(gtk_path)
    text_chars = text_by_default(emoji_data_path)
    rows = []
    for code, emoji in shortcodes.items():
        if code in cut_short:
            continue
        unlisted = (len(gtk), code.replace("_", " "), emoji)
        place, name, shown = gtk.get(emoji.replace(VS16, ""), unlisted)
        rows.append((place, code, as_emoji(shown, text_chars), name))
    rows.sort(key=lambda row: (row[0], row[1]))

    out = sys.stdout
    out.write("// Written by web/scripts/emoji-data.py: don't edit it, run that again.\n")
    out.write("// Shortcodes: GitHub's gemoji names (MIT). Names and order: Unicode's CLDR.\n")
    out.write("// Each emoji, its shortcode and its name, in Unicode's order: one line each.\n")
    out.write("export const EMOJI_LINES = `\n")
    for _, code, shown, name in rows:
        out.write(f"{shown} {code} {name}\n".replace("`", "'"))
    out.write("`\n")


if __name__ == "__main__":
    main(*sys.argv[1:4])
