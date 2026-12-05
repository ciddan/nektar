"""Runs FLM's remove command while guarding requests that could use its files."""
import json
import os
import subprocess
import threading
from collections import Counter
from contextlib import contextmanager

if __package__:
    from .model_library import folder_size
    from .model_pulls import PullError
    from .pull_progress import ANSI
else:
    from model_library import folder_size
    from model_pulls import PullError
    from pull_progress import ANSI


def uses(tag, affected):
    if not tag:
        return bool(affected)  # FLM can use its loaded model when the caller omits one.
    # FLM accepts a bare family or a tag prefixed with a namespace.
    tag = tag.split("/", 1)[-1]
    return any(tag == model or tag == model.partition(":")[0] for model in affected)


class ModelRemoval:
    def __init__(self, library, pulls):
        self.library = library
        self.pulls = pulls
        self._lock = threading.Lock()
        self._active = Counter()
        self._affected = set()

    @contextmanager
    def chat(self, tag):
        tag = tag if isinstance(tag, str) else None
        with self._lock:
            if uses(tag, self._affected):
                raise PullError(409, "Wait for this model’s removal to finish.")
            self._active[tag] += 1
        try:
            yield
        finally:
            with self._lock:
                self._active[tag] -= 1
                if not self._active[tag]:
                    del self._active[tag]

    @contextmanager
    def _reserve(self, affected):
        with self._lock:
            if any(uses(tag, affected) for tag in self._active):
                raise PullError(409, "Wait for the reply using this model or its dependants to finish.")
            self._affected = affected
        try:
            yield
        finally:
            with self._lock:
                self._affected = set()

    def _targets(self, tag):
        self.library.invalidate()
        inventory, error = self.library.inventory()
        if inventory is None:
            raise PullError(503, error)
        if tag.startswith("-") or tag not in inventory:
            raise PullError(404, "This model is absent from the FastFlowLM catalog.")

        model_store = self.library.flm
        entries = model_store.catalog()
        displayed = model_store.model_folders(entries.get(tag))
        family, _, variant = tag.partition(":")
        try:
            with open(self.pulls.catalog_path(), encoding="utf-8") as file:
                catalog = json.load(file)["models"]
            entry = catalog[family][variant]
        except (OSError, KeyError, TypeError, ValueError):
            raise PullError(409, "Could not locate this model’s folder in FastFlowLM’s catalog.") from None
        folders = model_store.model_folders(entry)
        if not displayed or not folders or folders[0] != displayed[0]:
            raise PullError(409, "The model’s folder differs from the one configured in FastFlowLM.")
        preferred = entry.get("preferred_source")
        if isinstance(preferred, dict) and preferred.get("name", entry["name"]) != entry["name"]:
            raise PullError(409, "The model’s alternate source uses a different folder. Check the folder in FastFlowLM.")
        folder = folders[0]
        if folder.is_symlink():
            raise PullError(409, "This model’s folder is a symbolic link. Check its location in FastFlowLM.")
        if not folder.is_dir():
            raise PullError(404, "This model has no files in the local FastFlowLM store.")

        paths = {}
        for candidate in inventory:
            family, _, variant = candidate.partition(":")
            model = catalog.get(family, {}).get(variant, {})
            paths[candidate] = model_store.model_folders(model)
        shared = {candidate for candidate, own in paths.items() if candidate != tag and own
                  and os.path.realpath(own[0]) == os.path.realpath(folder)}
        affected = {tag} | shared
        dependants = set()
        for candidate, details in inventory.items():
            # FLM lists dependency tags separately from their shared base.
            base = details.get("base_model")
            if not isinstance(base, str) or not uses(base, {tag} | shared):
                continue
            affected.add(candidate)
            own = paths[candidate]
            if candidate not in shared and own and own[0].is_dir():
                dependants.add(candidate)
        return folder, affected, shared, dependants

    def preview(self, tag, loaded_models):
        if error := self.pulls.store_error():
            raise PullError(503, error)
        folder, affected, shared, dependants = self._targets(tag)
        loaded = loaded_models()
        return {
            "disk_bytes": folder_size(folder),
            "shared": sorted(shared),
            "dependants": sorted(dependants),
            "loaded": None if loaded is None else sorted(model for model in loaded if uses(model, affected)),
        }

    def remove(self, tag, confirmed_models, confirmed_loaded, upstream_status):
        with self.pulls.removal_slot():
            if error := self.pulls.store_error():
                raise PullError(503, error)
            folder, affected, shared, dependants = self._targets(tag)
            if missing := (shared | dependants) - confirmed_models:
                raise PullError(409, "Confirm removal after reviewing the affected models: " + ", ".join(sorted(missing)))
            with self._reserve(affected):
                loaded, active = upstream_status()
                loaded_affected = loaded is not None and any(uses(model, affected) for model in loaded)
                if active and (not loaded or loaded_affected):
                    raise PullError(409, "FastFlowLM is busy. Wait for the active request to finish.")
                if loaded_affected and not confirmed_loaded:
                    raise PullError(409, "A model affected by this removal is loaded. Review the confirmation again.")
                self._remove_files(tag, folder)
                self.pulls.forget(affected)
                return sorted(affected)

    def _remove_files(self, tag, folder):
        try:
            result = subprocess.run([self.library.executable, "remove", tag], stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    text=True, errors="replace", timeout=30)
        except (OSError, subprocess.TimeoutExpired) as e:
            raise PullError(502, f"Could not finish removing the model: {e}") from e
        finally:
            self.library.invalidate()
        if result.returncode or os.path.lexists(folder):
            lines = ANSI.sub("", result.stdout).strip().splitlines()[-4:]
            message = "FastFlowLM could not remove the model folder."
            if lines:
                message += "\n" + "\n".join(lines)[-800:]
            raise PullError(502, message)
