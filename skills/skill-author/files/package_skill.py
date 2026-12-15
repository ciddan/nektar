#!/usr/bin/env python3
"""Packages a Nektar skill as the zip Nektar's Import reads, and checks it as Import would.

    python3 package_skill.py SKILL_FOLDER [-o OUT_FOLDER]
    python3 package_skill.py --check SKILL_ZIP

SKILL_FOLDER holds:

    manifest.json     {"name": "...", "description": "...",
                       "files": [{"name": "workflow.json", "description": "..."}, ...]}
                      and, for a skill that describes a type of document, "document_type":
                      "recipe"; for one only the user chooses, "manual": true
    instructions.md   the skill's instructions, as the model will read them
    <each file the manifest lists, under its own name>

The zip is written to OUT_FOLDER (/work/out by default) as <name>-skill.zip: skill.json, and
the files under files/, stored uncompressed, each with its size and SHA-256. Nothing is written
when a check fails: every problem is printed, and the exit code is 1.
"""

import argparse
import hashlib
import json
import mimetypes
import re
import sys
import time
import unicodedata
import zipfile
from pathlib import Path

FORMAT = "nektar-skill"
VERSION = 1
MOST_FILES = 10
FILE_BYTES = 16 << 20
ALL_BYTES = 32 << 20
FILE_DESCRIPTION = 4000
NAME_CHARS = 100
DEVICES = {"CON", "PRN", "AUX", "NUL"}
MIME_TOKEN = re.compile(r"^[A-Za-z0-9!#$&\-^_.+]+$")

# Types Python's table may lack, or gives otherwise than Nektar's page does.
KNOWN_TYPES = {
    ".json": "application/json",
    ".md": "text/markdown",
    ".txt": "text/plain",
    ".py": "text/x-python",
    ".csv": "text/csv",
    ".yaml": "application/yaml",
    ".yml": "application/yaml",
    ".toml": "application/toml",
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".webp": "image/webp",
}


def valid_file_name(name):
    """As Nektar's store takes a skill file's name: one path segment, no leading dot."""
    return (
        bool(name)
        and len(name) <= NAME_CHARS
        and name.strip() == name
        and not name.startswith(".")
        and not any(c in "/\\" or unicodedata.category(c) == "Cc" for c in name)
    )


def safe_name(name):
    """A file's name made safe to unzip anywhere, as Nektar's export makes it."""
    safe = "".join(
        "_" if unicodedata.category(c) == "Cc" or c in '/\\<>:"|?*' else c for c in name
    )
    if safe.startswith("."):
        safe = "_" + safe[1:]
    kept = safe.rstrip(". ")
    if len(kept) < len(safe):
        safe = kept + "_"
    if not safe:
        return "file"
    stem = safe.split(".")[0].rstrip().upper()
    numbered_device = (
        stem[:3] in ("COM", "LPT") and len(stem) == 4 and stem[3].isdigit() and stem[3] != "0"
    )
    if stem in DEVICES or numbered_device:
        safe = "_" + safe
    return safe


def numbered(name, n):
    dot = name.rfind(".")
    if dot > 0:
        return f"{name[:dot]} ({n}){name[dot:]}"
    return f"{name} ({n})"


def archive_paths(names):
    taken, paths = [], []
    for name in names:
        safe = safe_name(name)
        chosen, n = safe, 2
        while chosen.lower() in taken:
            chosen = numbered(safe, n)
            n += 1
        taken.append(chosen.lower())
        paths.append(f"files/{chosen}")
    return paths


def archive_name(skill_name):
    """<name>-skill.zip: lower case, runs of other characters as one dash, as Nektar names it."""
    slug = ""
    for c in skill_name.lower():
        if c.isalnum():
            slug += c
        elif slug and not slug.endswith("-"):
            slug += "-"
    slug = slug[:60].rstrip("-")
    if not slug or slug == "skill":
        return "skill.zip"
    return f"{slug}.zip" if slug.endswith("-skill") else f"{slug}-skill.zip"


def mime_of(name):
    suffix = Path(name).suffix.lower()
    mime = KNOWN_TYPES.get(suffix) or mimetypes.guess_type(name)[0]
    return mime if mime and plain_mime(mime) else "application/octet-stream"


def plain_mime(mime):
    if len(mime) > 127 or mime.count("/") != 1:
        return False
    kind, sub = mime.split("/")
    return bool(MIME_TOKEN.match(kind)) and bool(MIME_TOKEN.match(sub))


def read_folder(folder):
    """The skill a folder holds, and every problem with it."""
    problems = []
    manifest_path = folder / "manifest.json"
    instructions_path = folder / "instructions.md"
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return None, [f"{manifest_path} is missing."]
    except (json.JSONDecodeError, UnicodeDecodeError) as error:
        return None, [f"{manifest_path} isn't JSON: {error}"]
    if not isinstance(manifest, dict):
        return None, ["manifest.json must be an object."]
    try:
        instructions = instructions_path.read_text(encoding="utf-8")
    except FileNotFoundError:
        instructions = ""
        problems.append(f"{instructions_path} is missing: the skill needs instructions.")

    name = manifest.get("name")
    description = manifest.get("description")
    if not isinstance(name, str) or not name.strip():
        problems.append("manifest.json needs a name.")
        name = ""
    if not isinstance(description, str) or not description.strip():
        problems.append(
            "manifest.json needs a description: the line that tells the model when to use "
            "the skill."
        )
        description = ""
    if not instructions.strip():
        problems.append("instructions.md is empty.")
    document_type = manifest.get("document_type")
    if document_type is not None and (
        not isinstance(document_type, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,39}", document_type)
    ):
        problems.append(
            "manifest.json's document_type is a short name in lower case: letters, digits and _, "
            "starting with a letter, as character_bible."
        )
        document_type = None
    manual = manifest.get("manual", False)
    if not isinstance(manual, bool):
        problems.append("manifest.json's manual is true or false.")
        manual = False

    files = manifest.get("files", [])
    if not isinstance(files, list):
        problems.append("manifest.json's files must be a list.")
        files = []
    if len(files) > MOST_FILES:
        problems.append(f"A skill carries at most {MOST_FILES} files; this lists {len(files)}.")
    seen, total, kept = set(), 0, []
    for i, entry in enumerate(files):
        if not isinstance(entry, dict) or not isinstance(entry.get("name"), str):
            problems.append(f"files[{i}] needs a name.")
            continue
        file_name = entry["name"]
        file_description = entry.get("description", "")
        if not valid_file_name(file_name):
            problems.append(
                f"\"{file_name}\": a file's name can't be empty, start with a dot, hold a slash "
                f"or a control character, have spaces around it, or be longer than "
                f"{NAME_CHARS} characters."
            )
            continue
        if file_name in seen:
            problems.append(f"\"{file_name}\" is listed twice.")
            continue
        if file_name.lower() in ("instructions.md", "manifest.json"):
            problems.append(
                f"\"{file_name}\" is the skill itself, not one of its files: the skill carries its "
                "instructions, and the model gets them when it loads it. Take it out of files."
            )
            continue
        seen.add(file_name)
        if not isinstance(file_description, str) or not file_description.strip():
            problems.append(
                f"\"{file_name}\" needs a description: what it is and how to use it, which the "
                "model reads beside the instructions."
            )
            file_description = file_description if isinstance(file_description, str) else ""
        elif len(file_description) > FILE_DESCRIPTION:
            problems.append(
                f"\"{file_name}\"'s description is {len(file_description)} characters; at most "
                f"{FILE_DESCRIPTION}."
            )
        path = folder / file_name
        if not path.is_file():
            problems.append(f"\"{file_name}\" isn't in {folder}.")
            continue
        data = path.read_bytes()
        if len(data) > FILE_BYTES:
            problems.append(f"\"{file_name}\" is {len(data)} bytes; a file is at most 16 MB.")
        total += len(data)
        kept.append((file_name, file_description, data))
    if total > ALL_BYTES:
        problems.append(f"The files are {total} bytes together; at most 32 MB.")
    problems.extend(check_workflows(kept))
    skill = {
        "name": name.strip(),
        "description": description.strip(),
        "instructions": instructions.strip() + "\n",
        "document_type": document_type,
        "manual": manual,
        "files": kept,
    }
    return skill, problems


def check_workflows(files):
    """A JSON file in ComfyUI's editor format, not the API's, can't run: say so."""
    problems = []
    for name, _, data in files:
        if not name.lower().endswith(".json"):
            continue
        try:
            graph = json.loads(data)
        except (json.JSONDecodeError, UnicodeDecodeError):
            continue
        if isinstance(graph, dict) and "nodes" in graph and "links" in graph:
            problems.append(
                f"\"{name}\" is a ComfyUI workflow in the editor's format: Nektar runs the API "
                "format. Ask the user for it, from ComfyUI's Workflow → Export (API)."
            )
    return problems


def build_zip(skill):
    """The zip's bytes: skill.json first, then the files, all stored uncompressed."""
    names = [name for name, _, _ in skill["files"]]
    paths = archive_paths(names)
    updated = int(time.time() * 1000)
    fields = {
        "name": skill["name"],
        "description": skill["description"],
        "instructions": skill["instructions"],
        "updated": updated,
    }
    # only when set, as Nektar's own exports
    if skill.get("document_type"):
        fields["document_type"] = skill["document_type"]
    if skill.get("manual"):
        fields["manual"] = True
    manifest = {
        "format": FORMAT,
        "version": VERSION,
        "skill": fields,
        "files": [
            {
                "name": name,
                "path": path,
                "description": description,
                "mime": mime_of(name),
                "size": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
            }
            for (name, description, data), path in zip(skill["files"], paths)
        ],
    }
    entries = [("skill.json", (json.dumps(manifest, indent=2, ensure_ascii=False) + "\n").encode())]
    entries += [(path, data) for (_, _, data), path in zip(skill["files"], paths)]
    from io import BytesIO

    buffer = BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_STORED) as archive:
        stamp = time.localtime(updated / 1000)[:6]
        for path, data in entries:
            info = zipfile.ZipInfo(path, date_time=max(stamp, (1980, 1, 1, 0, 0, 0)))
            info.compress_type = zipfile.ZIP_STORED
            archive.writestr(info, data)
    return buffer.getvalue()


def check_zip(data):
    """Every reason Nektar's Import would refuse the zip; none when it reads it."""
    from io import BytesIO

    try:
        archive = zipfile.ZipFile(BytesIO(data))
    except zipfile.BadZipFile:
        return ["The file isn't a zip file, or is damaged."]
    problems = []
    entries = {}
    for info in archive.infolist():
        if info.is_dir():
            continue
        if info.compress_type != zipfile.ZIP_STORED or info.flag_bits & 1:
            problems.append(
                f"{info.filename} is compressed or encrypted: Nektar reads only files stored "
                "as they are."
            )
            continue
        try:
            entries[info.filename] = archive.read(info)
        except (zipfile.BadZipFile, OSError) as error:
            problems.append(f"{info.filename} is damaged: {error}")
    if "skill.json" not in entries:
        return problems + ["The zip has no skill.json: it isn't a Nektar skill."]
    try:
        manifest = json.loads(entries["skill.json"])
    except (json.JSONDecodeError, UnicodeDecodeError):
        return problems + ["skill.json isn't JSON."]
    if manifest.get("format") != FORMAT or not isinstance(manifest.get("version"), int):
        return problems + ["skill.json isn't a Nektar skill's."]
    if manifest["version"] > VERSION:
        problems.append("skill.json is of a newer version than this Nektar reads.")
    skill = manifest.get("skill") or {}
    if not isinstance(skill.get("name"), str) or not isinstance(skill.get("instructions"), str):
        problems.append("skill.json's skill needs a name and instructions.")
    files = manifest.get("files", [])
    if len(files) > MOST_FILES:
        problems.append(f"A skill carries at most {MOST_FILES} files.")
    names, total = set(), 0
    for file in files:
        name, path = file.get("name"), file.get("path")
        if not isinstance(name, str) or not valid_file_name(name):
            problems.append(f"{name!r} isn't a name a skill's file can have.")
            continue
        if name in names:
            problems.append(f"\"{name}\" is in skill.json twice.")
        names.add(name)
        if path not in entries:
            problems.append(f"\"{name}\" is in skill.json but not in the zip ({path}).")
            continue
        data = entries[path]
        total += len(data)
        if len(data) > FILE_BYTES:
            problems.append(f"\"{name}\" is over 16 MB.")
        sha256 = file.get("sha256")
        if sha256 is not None and sha256.lower() != hashlib.sha256(data).hexdigest():
            problems.append(f"\"{name}\"'s bytes don't match its SHA-256 in skill.json.")
        if len(file.get("description") or "") > FILE_DESCRIPTION:
            problems.append(f"\"{name}\"'s description is over {FILE_DESCRIPTION} characters.")
    if total > ALL_BYTES:
        problems.append("The files are over 32 MB together.")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("source", help="the skill's folder, or with --check a skill's zip")
    parser.add_argument("-o", "--out", default="/work/out", help="where the zip goes")
    parser.add_argument("--check", action="store_true", help="check a zip, writing nothing")
    args = parser.parse_args()

    if args.check:
        problems = check_zip(Path(args.source).read_bytes())
        for problem in problems:
            print(f"- {problem}")
        print("Nektar's Import reads it." if not problems else "Import would refuse it.")
        return 1 if problems else 0

    skill, problems = read_folder(Path(args.source))
    if problems:
        print("The skill can't be packaged yet:")
        for problem in problems:
            print(f"- {problem}")
        return 1
    data = build_zip(skill)
    problems = check_zip(data)
    if problems:
        print("The zip came out wrong (a fault of this script):")
        for problem in problems:
            print(f"- {problem}")
        return 1
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    target = out / archive_name(skill["name"])
    target.write_bytes(data)
    print(f"Wrote {target} ({len(data)} bytes): \"{skill['name']}\" with {len(skill['files'])} file(s).")
    for name, _, file_data in skill["files"]:
        print(f"- {name} ({len(file_data)} bytes, {mime_of(name)})")
    print("The user adds it in the skill library with Import (the upload button beside New skill).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
