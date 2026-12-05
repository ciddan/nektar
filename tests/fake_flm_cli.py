#!/usr/bin/env python3
"""The version, list, and pull commands used by the model library tests."""
import json
import os
import sys
import time
from pathlib import Path


def main(args):
    if args == ["version"]:
        print("FLM v1.0.14")
        return 0
    catalog = json.loads(Path(os.environ["FLM_CONFIG_PATH"]).read_text())
    model_dir = Path(os.environ["FLM_MODEL_PATH"]) / catalog["model_path"]
    entries = {f"{family}:{size}": entry for family, sizes in catalog["models"].items()
               for size, entry in sizes.items()}

    def pull(entry):
        folder = model_dir / entry["name"]
        folder.mkdir(parents=True, exist_ok=True)
        if entry.get("fake_pull_failure") or os.environ.get("FAKE_FLM_PULL") == "integrity":
            print("[FLM]  Downloaded file size or hash did not match.")
            for attempt in range(4):
                print(f"[FLM]  Download failed (attempt {attempt + 1})")
            return 1
        (folder / "config.json").write_text("{}")
        for name in entry.get("files", []):
            target = folder / name
            if target.is_file():
                continue
            chunk = b"x" * 4096
            part = target.with_name(target.name + ".part")
            remaining = 128 * 1024 - (part.stat().st_size if part.exists() else 0)
            with part.open("ab", buffering=0) as file:
                while remaining > 0:
                    time.sleep(0.08)
                    block = chunk[:remaining]
                    file.write(block)
                    remaining -= len(block)
            if os.environ.get("FAKE_FLM_PULL") == "unready":
                print("the file was left incomplete")
                return 0
            part.replace(target)
        return 0

    if len(args) == 2 and args[0] == "pull" and args[1] in entries:
        entry = entries[args[1]]
        if entry.get("base_model"):
            result = pull(entries[entry["base_model"]])
            if result:
                return result
        return pull(entry)
    if args != ["list", "--json", "--filter", "all"]:
        print(f"unexpected arguments: {args}", file=sys.stderr)
        return 2

    def files_present(entry):
        return all((model_dir / entry["name"] / file).is_file()
                   for file in entry.get("files", ["config.json"]))

    models = []
    for tag, entry in entries.items():
        base = entry.get("base_model")
        installed = files_present(entry) and (not base or base in entries and files_present(entries[base]))
        models.append({**entry, "name": tag, "model": tag, "installed": installed})
    print(json.dumps({"models": models}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
