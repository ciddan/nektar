"""What the sandbox has, a few lines for the model, written into the image when it is built.

The server reads it from there (sandbox.rs) and puts it in the description of the tool, so it
can't drift from what is installed.
"""

import platform
import shutil
import subprocess
from importlib.metadata import PackageNotFoundError, version

PYTHON = [
    ("Pillow", "pillow"),
    ("NumPy", "numpy"),
    ("pandas", "pandas"),
    ("Matplotlib", "matplotlib"),
    ("openpyxl", "openpyxl"),
    ("python-docx", "python-docx"),
    ("pypdf", "pypdf"),
    ("lxml", "lxml"),
    ("Beautiful Soup", "beautifulsoup4"),
    ("PyYAML", "pyyaml"),
]

COMMANDS = [
    ("Text and files", "grep sed gawk rg fd jq diff patch file tree bc"),
    ("Archives", "tar zip unzip xz zstd"),
    ("Data", "sqlite3"),
    ("Pictures and media", "magick convert ffmpeg ffprobe exiftool"),
    ("PDF", "pdftotext pdfimages pdftoppm pdfinfo qpdf"),
    ("Version control", "git"),
]


def package(name: str, dist: str) -> str:
    try:
        return f"{name} {version(dist)}"
    except PackageNotFoundError:
        return ""


def first_word_of(*command: str) -> str:
    """The version a command prints first, without a leading v."""
    try:
        out = subprocess.run(command, capture_output=True, text=True, check=False).stdout
        return out.split()[0].removeprefix("v") if out.split() else ""
    except OSError:
        return ""


def ffmpeg_version() -> str:
    try:
        first = subprocess.run(
            ["ffmpeg", "-version"], capture_output=True, text=True, check=False
        ).stdout.split("\n")[0]
        return first.split()[2]
    except (OSError, IndexError):
        return ""


packages = ", ".join(filter(None, (package(n, d) for n, d in PYTHON)))
print(f"Python {platform.python_version()}, with {packages}.")
runtimes = [
    (name, first_word_of(command, "--version"))
    for name, command in [("Node", "node"), ("bun", "bun")]
]
# deno --version: "deno 2.9.9 (stable, ...)"
deno = first_word_of("sh", "-c", "deno --version | cut -d' ' -f2")
runtimes.append(("Deno", deno))
found = [f"{name} {v}" for name, v in runtimes if v]
if found:
    print(f"JavaScript and TypeScript: {', '.join(found)}.")
for label, names in COMMANDS:
    found = [name for name in names.split() if shutil.which(name)]
    if found:
        print(f"{label}: {' '.join(found)}.")
ffmpeg = ffmpeg_version()
if ffmpeg:
    print(f"(ffmpeg {ffmpeg}; coreutils, bash and sh as usual.)")
