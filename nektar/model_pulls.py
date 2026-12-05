"""Owns the single FastFlowLM pull process and publishes snapshots for the UI."""
import os
import re
import shutil
import signal
import subprocess
import threading
import uuid
from collections import deque
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

if __package__:
    from .flm import BUILTIN_MODEL_LIST, default_models_dirs
    from .pull_progress import ANSI, PullProgress
else:
    from flm import BUILTIN_MODEL_LIST, default_models_dirs
    from pull_progress import ANSI, PullProgress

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
    progress: PullProgress
    process: subprocess.Popen
    bytes_total: int | None = None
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
        self._removing = False

    def catalog_path(self):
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
            return "Model management needs a local FastFlowLM backend."
        path = self.catalog_path()
        if path is None:
            return "Set FLM_CONFIG_PATH to the catalog used by your FastFlowLM installation."
        root = default_models_dirs([path])[0]
        if os.path.realpath(root) != os.path.realpath(self.library.flm.models_dirs[0]):
            return "FLM_MODEL_PATH and nektar’s models directory must point to the same store."
        return None

    def start(self, tag):
        with self._changed:
            if self._removing:
                raise PullError(409, "Wait for the model removal to finish.")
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
            if reason := self.library.unavailable_reason(tag, inventory[tag], self.library.flm.catalog()):
                raise PullError(409, reason)
            base = inventory[tag].get("base_model")
            tags = (tag, base) if isinstance(base, str) and base in inventory and not inventory[base]["installed"] else (tag,)
            progress = PullProgress(self.library.flm.models_dirs[0], tags)
            try:
                process = subprocess.Popen([self.library.executable, "pull", tag], stdin=subprocess.DEVNULL,
                                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                           start_new_session=True)
            except OSError as e:
                raise PullError(503, f"Could not start FastFlowLM: {e}") from e
            job = Pull(uuid.uuid4().hex, tag, tags, progress, process)
            self._job = job
            self._worker = threading.Thread(target=self._run, args=(job,), daemon=True)
            self._worker.start()
            return job.snapshot()

    @contextmanager
    def removal_slot(self):
        with self._changed:
            if self._closing or self._removing or (self._job and self._job.phase in ACTIVE):
                raise PullError(409, "Wait for the current model operation to finish.")
            self._removing = True
        try:
            yield
        finally:
            with self._changed:
                self._removing = False

    def snapshot(self):
        with self._changed:
            return self._job.snapshot() if self._job else None

    def pending_tags(self, include_unconfirmed=False):
        with self._changed:
            phases = ACTIVE | {"unconfirmed", "incompatible"} if include_unconfirmed else ACTIVE
            return self._job.tags if self._job and self._job.phase in phases else ()

    def forget(self, tags):
        with self._changed:
            if self._job and self._job.phase not in ACTIVE and self._job.model in tags:
                self._job = None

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
            self._changed.wait_for(lambda: not self._removing)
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
            pending = b""
            with job.process.stdout as pipe:
                while block := pipe.read1(1024):
                    tail.append(block)
                    lines = re.split(br"[\r\n]", pending + block)
                    pending = lines.pop()[-4096:]
                    self._record_progress(job, lines)
            if pending:
                self._record_progress(job, [pending])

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
                model = inventory.get(job.model, {}) if inventory is not None else {}
                if model.get("installed"):
                    phase = "done"
                elif inventory is None:
                    phase = "unconfirmed"
                    message = "Couldn’t confirm the model is ready. " + (error or "")
                else:
                    entries = self.library.flm.catalog()
                    reason = self.library.unavailable_reason(job.model, {**entries.get(job.model, {}), **model}, entries)
                    if reason:
                        phase, message = "incompatible", reason
                    else:
                        message = "FastFlowLM did not report this model as ready."
        except Exception as e:
            message = str(e)
        finally:
            if job.process.poll() is None:
                signal_process(job.process, signal.SIGKILL)
                job.process.wait()
                self.library.invalidate()
            if message and phase == "failed":
                output = ANSI.sub("", b"".join(tail.copy()).decode(errors="replace"))
                if "Downloaded file size or hash did not match." in output:
                    message = "A downloaded file did not match FastFlowLM’s expected size or hash."
                details = "\n".join(output.strip().splitlines()[-16:])[-1800:]
                if details:
                    message += "\n" + details
            with self._changed:
                job.bytes_done, job.bytes_total = job.progress.measure()
                job.phase, job.message = phase, message
                self._changed.notify_all()

    def _record_progress(self, job, lines):
        with self._changed:
            if job.phase not in ACTIVE:
                return
            for line in lines:
                job.progress.accept(line.decode(errors="replace"))
            job.bytes_done, job.bytes_total = job.progress.measure()
            self._changed.notify_all()

    def _wait(self, job):
        while True:
            try:
                return job.process.wait(timeout=PROGRESS_INTERVAL)
            except subprocess.TimeoutExpired:
                with self._changed:
                    cancelling = job.phase == "cancelling"
                    job.bytes_done, job.bytes_total = job.progress.measure()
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
