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

## The zip Import reads

`package_skill.py` makes it; this is what it holds, should you need to check one.

- `skill.json`:
  `{"format": "nektar-skill", "version": 1, "skill": {"name", "description", "instructions",
  "updated"}, "files": [{"name", "path", "description", "mime", "size", "sha256"}]}`
- `files/<name>`: each file, its name made safe to unzip (characters `\ / : * ? " < > |` and
  control characters as `_`).
- Every entry stored, not compressed: Import refuses a compressed zip. `zip -0` makes one.
- `python3 package_skill.py --check <zip>` says whether Import reads a zip.
