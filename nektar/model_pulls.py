"""Owns the single FastFlowLM pull process and publishes snapshots for the UI."""
import json
import os
import re
import shutil
import signal
import subprocess
import threading
import uuid
from collections import deque
from dataclasses import dataclass
from pathlib import Path

if __package__:
    from .flm import BUILTIN_MODEL_LIST, default_models_dirs
else:
    from flm import BUILTIN_MODEL_LIST, default_models_dirs

ACTIVE = {"downloading", "cancelling", "verifying"}
PROGRESS_INTERVAL = 1
STOP_TIMEOUT = 2


class PullError(Exception):
    def __init__(self, status, message):
        super().__init__(message)
        self.status = status


@dataclass
class Pull:
    id: str
    model: str
    tags: tuple
    files: tuple
    process: subprocess.Popen
    bytes_total: int | None
    bytes_done: int = 0
    phase: str = "downloading"
    message: str | None = None

    def snapshot(self):
        return {key: getattr(self, key) for key in
                ("id", "model", "phase", "bytes_done", "bytes_total", "message")}


class ModelPulls:
    def __init__(self, library, local_backend=True):
        self.library = library
        self.local_backend = local_backend
        self._changed = threading.Condition()
        self._job = None
        self._worker = None
        self._closing = False

    def _catalog_path(self):
        # Match the CLI's lookup order, including a portable or relocated installation.
        executable = shutil.which(self.library.executable)
        directory = Path(executable).resolve().parent if executable else Path.cwd()
        configured = os.environ.get("FLM_CONFIG_PATH")
        for path in (configured, directory / "model_list.json", Path.cwd() / "model_list.json",
                     directory.parent / "share/flm/model_list.json", BUILTIN_MODEL_LIST):
            if path and os.path.isfile(path):
                return path
        return None

    def store_error(self):
        if not self.local_backend:
            return "Downloads need a local FastFlowLM backend."
        path = self._catalog_path()
        if path is None:
            return "Set FLM_CONFIG_PATH to the catalog used by your FastFlowLM installation."
        root = default_models_dirs([path])[0]
        if os.path.realpath(root) != os.path.realpath(self.library.flm.models_dirs[0]):
            return "Downloads need FLM_MODEL_PATH and nektar’s models directory to point to the same store."
        return None

    def _progress_files(self, tags, inventory):
        path = self._catalog_path()
        root = Path(self.library.flm.models_dirs[0])
        try:
            with open(path, encoding="utf-8") as file:
                catalog = json.load(file)["models"]
        except (OSError, ValueError, KeyError, TypeError):
            return (), None
        files = set()
        total = 0
        for tag in tags:
            family, _, variant = tag.partition(":")
            try:
                entry = catalog[family][variant]
                name = entry["name"]
                expected = inventory[tag].get("files") or entry["files"]
                size = inventory[tag]["size"]
            except (KeyError, TypeError):
                return (), None
            if (not isinstance(name, str) or not name or Path(name).name != name or name in (".", "..")
                    or not isinstance(size, int) or size <= 0 or not isinstance(expected, list) or not expected):
                return (), None
            for file in expected:
                if not isinstance(file, str) or not file or Path(file).is_absolute() or ".." in Path(file).parts:
                    return (), None
                files.add(root / name / file)
            total += size
        return tuple(files), total

    def start(self, tag):
        with self._changed:
            if self._closing or (self._job and self._job.phase in ACTIVE):
                raise PullError(409, "A model download is already running.")
            if error := self.store_error():
                raise PullError(503, error)
            inventory, error = self.library.inventory()
            if inventory is None:
                raise PullError(503, error)
            if tag.startswith("-") or tag not in inventory:
                raise PullError(404, "This model is absent from the FastFlowLM catalog.")
            if inventory[tag]["installed"]:
                raise PullError(409, "This model is already installed.")
            base = inventory[tag].get("base_model")
            tags = (tag, base) if isinstance(base, str) and base in inventory and not inventory[base]["installed"] else (tag,)
            files, total = self._progress_files(tags, inventory)
            try:
                process = subprocess.Popen([self.library.executable, "pull", tag], stdin=subprocess.DEVNULL,
                                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                           start_new_session=True)
            except OSError as e:
                raise PullError(503, f"Could not start FastFlowLM: {e}") from e
            job = Pull(uuid.uuid4().hex, tag, tags, files, process, total, downloaded_bytes(files))
            self._job = job
            self._worker = threading.Thread(target=self._run, args=(job,), daemon=True)
            self._worker.start()
            return job.snapshot()

    def snapshot(self):
        with self._changed:
            return self._job.snapshot() if self._job else None

    def pending_tags(self):
        with self._changed:
            return self._job.tags if self._job and self._job.phase in ACTIVE else ()

    def get(self, job_id):
        with self._changed:
            if self._job is None or self._job.id != job_id:
                raise PullError(404, "That download is no longer available.")
            return self._job

    def stop(self, job_id):
        with self._changed:
            job = self.get(job_id)
            if job.phase == "downloading" and job.process.poll() is None:
                self._cancel(job)
            elif job.phase != "cancelling":
                raise PullError(409, "This download has already finished transferring.")
            return job.snapshot()

    def _cancel(self, job):
        job.phase = "cancelling"
        signal_process(job.process, signal.SIGTERM)
        self._changed.notify_all()

    def close(self):
        with self._changed:
            self._closing = True
            if self._job and self._job.phase == "downloading":
                self._cancel(self._job)
            worker = self._worker
        if worker:
            worker.join()

    def events(self, job):
        last = None
        while True:
            with self._changed:
                changed = self._changed.wait_for(lambda: job.snapshot() != last, timeout=10)
                event = job.snapshot() if changed else None
            yield event
            if event is not None:
                last = event
                if event["phase"] not in ACTIVE:
                    return

    def _run(self, job):
        tail = deque(maxlen=8)

        def drain():
            with job.process.stdout as pipe:
                while block := pipe.read1(1024):
                    tail.append(block)

        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        phase = "failed"
        message = None
        try:
            code = self._wait(job)
            reader.join(timeout=STOP_TIMEOUT)
            self.library.invalidate()
            with self._changed:
                cancelled = job.phase == "cancelling"
                if not cancelled and code == 0:
                    job.phase = "verifying"
                    self._changed.notify_all()
            if cancelled:
                phase = "cancelled"
            elif code:
                message = f"FastFlowLM exited with status {code}."
            else:
                inventory, error = self.library.inventory()
                if inventory is not None and inventory.get(job.model, {}).get("installed"):
                    phase = "done"
                else:
                    message = error or "FastFlowLM did not report this model as ready."
        except Exception as e:
            message = str(e)
        finally:
            if job.process.poll() is None:
                signal_process(job.process, signal.SIGKILL)
                job.process.wait()
                self.library.invalidate()
            if message:
                output = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", b"".join(tail.copy()).decode(errors="replace"))
                if "Downloaded file size or hash did not match." in output:
                    message = "A downloaded file did not match FastFlowLM’s expected size or hash."
                details = "\n".join(output.strip().splitlines()[-16:])[-1800:]
                if details:
                    message += "\n" + details
            with self._changed:
                job.bytes_done = downloaded_bytes(job.files)
                job.phase, job.message = phase, message
                self._changed.notify_all()

    def _wait(self, job):
        while True:
            try:
                return job.process.wait(timeout=PROGRESS_INTERVAL)
            except subprocess.TimeoutExpired:
                with self._changed:
                    cancelling = job.phase == "cancelling"
                    job.bytes_done = downloaded_bytes(job.files)
                    self._changed.notify_all()
                if cancelling:
                    try:
                        return job.process.wait(timeout=STOP_TIMEOUT)
                    except subprocess.TimeoutExpired:
                        signal_process(job.process, signal.SIGKILL)
                        return job.process.wait()


def signal_process(process, sig):
    try:
        os.killpg(process.pid, sig)
    except ProcessLookupError:
        pass


def downloaded_bytes(files):
    def size(path):
        try:
            return path.stat().st_size
        except OSError:
            return 0

    return sum(max(size(file), size(file.with_name(file.name + ".part"))) for file in files)
