#!/usr/bin/env python3
"""The version, list, pull, and remove commands used by the model library tests."""
import json
import os
import shutil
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

    def pull(tag, entry):
        folder = model_dir / entry["name"]
        folder.mkdir(parents=True, exist_ok=True)
        if entry.get("fake_pull_failure") or os.environ.get("FAKE_FLM_PULL") == "integrity":
            print("[FLM]  Downloaded file size or hash did not match.")
            for attempt in range(4):
                print(f"[FLM]  Download failed (attempt {attempt + 1})")
            return 1
        config = {}
        if entry.get("fake_config_version"):
            config["flm_version"] = entry["fake_config_version"]
        files = [name for name in entry.get("files", []) if not (folder / name).is_file()]
        sizes = {"config.json": len(json.dumps(config)), "vision.bin": 16384}
        mib = 1024 * 1024
        print(f"[FLM]  Model: {tag}\n[FLM]  Name: {entry['name']}", flush=True)
        if files and not entry.get("fake_omit_total"):
            total = sum(sizes.get(name, 131072) for name in files)
            print(f"[FLM]  Files to download ({total / mib:.2f} MB):", flush=True)
            for name in files:
                print(f"  - {name} ({sizes.get(name, 131072) / mib:.2f} MB)", flush=True)
        for i, name in enumerate(files, 1):
            target = folder / name
            print(f"[FLM]  Downloading {i}/{len(files)}: {name}", flush=True)
            if name == "config.json":
                target.write_text(json.dumps(config))
                continue
            chunk = b"x" * 4096
            part = target.with_name(target.name + ".part")
            size = sizes.get(name, 131072)
            remaining = size - (part.stat().st_size if part.exists() else 0)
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
        if entry.get("fake_inventory_unavailable"):
            (model_dir / ".inventory-unavailable").touch()
        print("[FLM]  All files verified successfully.")
        return 0

    if len(args) == 2 and args[0] == "pull" and args[1] in entries:
        entry = entries[args[1]]
        if entry.get("base_model"):
            result = pull(entry["base_model"], entries[entry["base_model"]])
            if result:
                return result
        return pull(args[1], entry)
    if len(args) == 2 and args[0] == "remove" and args[1] in entries:
        folder = model_dir / entries[args[1]]["name"]
        if os.environ.get("FAKE_FLM_REMOVE") == "failure":
            print("[ERROR]  Failed to remove model directory.")
        elif folder.is_dir():
            shutil.rmtree(folder)
        return 0
    if args != ["list", "--json", "--filter", "all"]:
        print(f"unexpected arguments: {args}", file=sys.stderr)
        return 2
    if (model_dir / ".inventory-unavailable").exists():
        print("inventory temporarily unavailable", file=sys.stderr)
        return 1

    def files_present(entry):
        folder = model_dir / entry["name"]
        config = folder / "config.json"
        if config.is_file() and json.loads(config.read_text()).get("flm_version") == "1.0.15":
            return False
        return all((folder / file).is_file()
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
