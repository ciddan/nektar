"""Inventory of models managed by the local FastFlowLM installation."""
import json
import os
import re
import shutil
import subprocess
import threading
import time
from pathlib import Path

LIST_TTL = 5
CLI_TIMEOUT = 4


class ModelLibrary:
    def __init__(self, flm, executable="flm"):
        self.flm = flm
        self.executable = executable
        self._lock = threading.Lock()
        self._version = None
        self._inventory = None, None
        self._expires = 0

    def _run(self, *args):
        result = subprocess.run([self.executable, *args], stdin=subprocess.DEVNULL,
                                capture_output=True, text=True, errors="replace", timeout=CLI_TIMEOUT)
        if result.returncode:
            detail = (result.stderr.strip() or result.stdout.strip())[-500:]
            raise ValueError(f"{' '.join(args)} exited {result.returncode}" + (f": {detail}" if detail else ""))
        return result.stdout.strip()

    def inventory(self):
        """An atomic snapshot shared by both /flm/models and the chat picker."""
        with self._lock:
            if time.monotonic() < self._expires:
                return self._inventory
            try:
                self._version = self._run("version")
                data = json.loads(self._run("list", "--json", "--filter", "all"))
                rows = data.get("models") if isinstance(data, dict) else None
                if not isinstance(rows, list):
                    raise ValueError("the CLI did not return a model list")
                by_tag = {}
                for row in rows:
                    tag = (row.get("model") or row.get("name")) if isinstance(row, dict) else None
                    if not isinstance(tag, str) or not tag or not isinstance(row.get("installed"), bool):
                        raise ValueError("the CLI returned an invalid model entry")
                    by_tag[tag] = row
                self._inventory = by_tag, None
            except (OSError, ValueError, subprocess.TimeoutExpired) as e:
                self._inventory = None, f"Could not read the FastFlowLM catalog with {self.executable}: {e}"
            self._expires = time.monotonic() + LIST_TTL
            return self._inventory

    def ready_models(self):
        rows, _ = self.inventory()
        if rows is None:
            return None
        return {tag for tag, row in rows.items() if row["installed"]}

    def invalidate(self):
        with self._lock:
            self._expires = 0

    def unavailable_reason(self, tag, metadata, entries):
        installed = version(self._version)
        if installed is None:
            return None
        for subject in (tag, metadata.get("base_model")):
            if not isinstance(subject, str):
                continue
            entry = entries.get(subject, {})
            folders = self.flm.model_folders(entry)
            info = metadata if subject == tag else entry
            if not folders or "file_sources" in info:
                continue
            try:
                with (folders[0] / "config.json").open(encoding="utf-8") as file:
                    config = json.load(file)
                target = version(config.get("flm_version")) if isinstance(config, dict) else None
            except (OSError, ValueError):
                continue
            if target and target > installed:
                artifact = "The downloaded config" if subject == tag else f"The config for base model {subject}"
                return (f"{artifact} targets FastFlowLM {'.'.join(map(str, target))}. "
                        f"This installation runs {'.'.join(map(str, installed))}.")
        return None

    def catalog(self, loaded):
        rows, error = self.inventory()
        entries = self.flm.catalog()
        disk_sizes = {}
        models = []
        for tag in rows if rows is not None else entries:
            entry = entries.get(tag, {})
            cli = rows[tag] if rows is not None else {}
            metadata = {**entry, **cli}
            folders = set()
            for folder in self.flm.model_folders(entry):
                if os.path.isdir(folder):
                    # Several configured search paths can point into the same model store.
                    folders.add(os.path.realpath(folder))
            for folder in folders:
                if folder not in disk_sizes:
                    disk_sizes[folder] = folder_size(folder)
            summary = model_summary(tag, metadata, loaded, folders, disk_sizes)
            summary["availability_error"] = (
                self.unavailable_reason(tag, metadata, entries) if cli.get("installed") is False else None
            )
            models.append(summary)
        sizes = tuple(disk_sizes.values())
        return {
            "models": models,
            "cli_error": error,
            "loaded_known": loaded is not None,
            "disk_bytes": sum(sizes) if all(size is not None for size in sizes) else None,
            "free_bytes": free_space(Path(self.flm.models_dirs[0])),
        }


def version(value):
    match = re.search(r"(?<!\d)(\d+)\.(\d+)\.(\d+)(?!\d)", value) if isinstance(value, str) else None
    return tuple(map(int, match.groups())) if match else None


def folder_size(folder):
    def onerror(error):
        raise error

    try:
        return sum(os.lstat(os.path.join(directory, file)).st_size
                   for directory, _, files in os.walk(folder, onerror=onerror)
                   for file in files if not os.path.islink(os.path.join(directory, file)))
    except OSError:
        return None


def free_space(folder):
    # For a fresh install, report the volume that will hold the new model directory.
    while not os.path.exists(folder) and folder.parent != folder:
        folder = folder.parent
    try:
        return shutil.disk_usage(folder).free
    except OSError:
        return None


def model_summary(tag, row, loaded, folders, disk_sizes):
    details = row.get("details")
    if not isinstance(details, dict):
        details = {}
    family = details.get("family") or tag.split(":", 1)[0]
    labels = row.get("label")
    if isinstance(labels, str):
        labels = [labels]
    labels = [label for label in labels if isinstance(label, str)] if isinstance(labels, list) else []
    kind = "chat"
    if row.get("model_kind") == "embedding" or family == "embed-gemma" or "embeddings" in labels:
        kind = "embedding"
    elif family in ("whisper-v3", "r2t2"):
        kind = "transcription"
    elif family == "d3" or "decision" in labels:
        kind = "decision"
    sizes = [disk_sizes[folder] for folder in folders]
    return {
        "tag": tag,
        "family": family,
        "parameters": details.get("parameter_size"),
        "quantization": details.get("quantization_level"),
        "context": row.get("default_context_length"),
        "download_bytes": row.get("size"),
        "memory_gb": row.get("footprint"),
        "vision": row.get("vlm") is True,
        "reasoning": details.get("think") is True or details.get("think_toggleable") is True,
        "audio": row.get("asr") is True or kind == "transcription",
        "labels": labels,
        "kind": kind,
        "base_model": row.get("base_model"),
        "installed": row.get("installed"),
        "on_disk": any(size is not None and size > 0 for size in sizes) or row.get("installed") is True,
        "disk_bytes": sum(sizes) if sizes and all(size is not None for size in sizes) else None,
        "loaded": None if loaded is None else tag in loaded,
    }
