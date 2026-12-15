# Nektar skills: the rules

## A skill

- **name**, **description** (when to use it), **instructions** (read when it's loaded).
- **Files:** at most 10, 16 MB each, 32 MB together. A file's name: at most 100 characters, no
  slash or backslash, no leading dot, no spaces around it; two files can't share one. Each file
  has a description of at most 4,000 characters.
- When the model loads the skill it is told each file's name, type, size and description. It
  reads a text file with read_skill_file (12,000 characters of it), and code finds the files in
  `/work/in/skills/<skill's name>/`.
- A JSON file that is a ComfyUI workflow in the API format gives the model the generate_image
  tool (comfyui.md).
- **document_type** (optional): the type of the user's documents it describes, as
  `character_bible`. Its instructions then say how such a document is laid out and written;
  with it loaded, the model may propose documents of that type, which the user approves. A type
  has one skill. In `manifest.json` as `"document_type": "character_bible"`.
- **manual** (optional): `true` keeps the skill from the model: only the user chooses it, for
  a message. In `manifest.json` as `"manual": true`.

## The zip Import reads

`package_skill.py` makes it; this is what it holds, should you need to check one.

- `skill.json`:
  `{"format": "nektar-skill", "version": 1, "skill": {"name", "description", "instructions",
  "updated", "document_type"?, "manual"?}, "files": [{"name", "path", "description", "mime", "size", "sha256"}]}`
- `files/<name>`: each file, its name made safe to unzip (characters `\ / : * ? " < > |` and
  control characters as `_`).
- Every entry stored, not compressed: Import refuses a compressed zip. `zip -0` makes one.
- `python3 package_skill.py --check <zip>` says whether Import reads a zip.
