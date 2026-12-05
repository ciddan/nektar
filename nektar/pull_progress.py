"""Progress for the files FastFlowLM says it will transfer in this pull."""
import re
import stat
from dataclasses import dataclass, field
from pathlib import Path

MIB = 1024 * 1024
ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
TOTAL = re.compile(r"Files to download \((\d+(?:\.\d+)?)\s+MB\):")
FILE = re.compile(r"- (.+) \(\d+(?:\.\d+)?\s+MB\)")
TRANSFER = re.compile(r"Downloading \d+/\d+: (.+)")


@dataclass
class Batch:
    directory: Path | None = None
    files: set[Path] = field(default_factory=set)
    total: int | None = None


class PullProgress:
    def __init__(self, models_dir, tags):
        self.root = Path(models_dir)
        self.tags = tags
        self.batches = {}
        self.batch = None
        self.reading_files = False

    def accept(self, line):
        line = ANSI.sub("", line).strip()
        if not line:
            return
        text = line.removeprefix("[FLM]").strip()
        if self.reading_files and (match := FILE.fullmatch(text)):
            self._add_file(match[1])
            return
        self.reading_files = False
        if text.startswith("Model: "):
            self.batch = self.batches.setdefault(text.removeprefix("Model: "), Batch())
        elif self.batch is not None:
            if text.startswith("Name: "):
                name = text.removeprefix("Name: ")
                if name and Path(name).name == name and name not in (".", ".."):
                    self.batch.directory = self.root / name
            elif match := TOTAL.fullmatch(text):
                # FLM labels the unit MB but divides by 1024 twice when printing this plan.
                self.batch.total = round(float(match[1]) * MIB)
                self.reading_files = True
            elif match := TRANSFER.fullmatch(text):
                self._add_file(match[1])

    def _add_file(self, name):
        path = Path(name)
        if self.batch.directory is not None and not path.is_absolute() and ".." not in path.parts and path.parts:
            self.batch.files.add(self.batch.directory / path)

    def measure(self):
        batches = [batch for batch in self.batches.values() if batch.files]
        files = {path for batch in batches for path in batch.files}
        done = sum(max(size(path), size(path.with_name(path.name + ".part"))) for path in files)
        if not all(self.batches.get(tag) and self.batches[tag].files for tag in self.tags):
            # A dependent pull can announce the base's batch well before the target's.
            return done, None
        if any(batch.total is None for batch in batches):
            return done, None
        total = sum(batch.total for batch in batches)
        if not total or done - total > len(batches) * (MIB * .005 + 1):
            return done, None
        # A total printed to two decimals can round down by up to 0.005 MiB per batch.
        return done, max(done, total)


def size(path):
    try:
        info = path.stat()
        return info.st_size if stat.S_ISREG(info.st_mode) else 0
    except OSError:
        return 0
