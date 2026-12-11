# Running code in a sandbox

With Settings → Advanced tool calling on, the chat's model can run Python or a shell script, to
read what was attached (a picture's metadata, a spreadsheet, a PDF's tables), calculate, or check
code. Each run is a Podman container of its own, from the image `deploy/sandbox/` describes: no
network, a read-only system, no capabilities, at most 1 GB of memory, 2 CPUs, 256 processes and 30
seconds. It sees the chat's files read-only, and writes to a 50 MB folder in its own memory, which
comes back to Nektar when the code ends; nothing in it reaches the network or this machine's disk.
With the switch on, each picture and document is also kept as it was attached, for the code to read.
The model is told each file's name in `/work/in` with the message that brought it, not in the run
tool's description: the tools come first in the prompt, and a new file there would have the server
read the whole conversation again, where it otherwise reads only what is new.

It needs Podman (`sudo dnf install podman`, or `sudo pacman -S podman`). Turning the switch on the
first time builds the image: Python and its libraries for data, pictures and documents, with
ffmpeg, ImageMagick, poppler, ripgrep, jq and the usual tools. It downloads about 300 MB (the base
image 43 MB, Debian's packages 192 MB, Python's 61 MB) and takes about 1 GB on disk; it built in a
minute here. Settings shows the build as it goes, and what the image has. To build it by hand
instead:

```bash
podman build -t localhost/nektar-sandbox:1 deploy/sandbox
```

Nektar finds `podman` on PATH, or where `NEKTAR_PODMAN` says.
