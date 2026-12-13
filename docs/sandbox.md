# Running code in a sandbox

With Settings → Advanced tool calling on, the chat's model can run Python, JavaScript or
TypeScript (with Node, bun or Deno), or a shell script, to read what was attached (a picture's metadata, a spreadsheet, a PDF's tables), calculate, or check
code. Each run is a Podman container of its own, from the image `deploy/sandbox/` describes: no
network, a read-only system, no capabilities, at most 1 GB of memory, 2 CPUs, 256 processes and 30
seconds. It sees the chat's files read-only, and writes to a 50 MB folder in its own memory, which
comes back to Nektar when the code ends; nothing in it reaches the network or this machine's disk.
With the switch on, each picture and document is also kept as it was attached, for the code to read.
The model is told each file's name in `/work/in` with the message that brought it, not in the run
tool's description: the tools come first in the prompt, and a new file there would have the server
read the whole conversation again, where it otherwise reads only what is new.

It needs Podman (`sudo dnf install podman`, or `sudo pacman -S podman`). Turning the switch on the
first time builds the image: Python and its libraries for data, pictures and documents, Node 26
(with npm), bun and Deno, with ffmpeg, ImageMagick, poppler, ripgrep, jq and the usual tools.
Node, bun and Deno are downloaded from their releases and checked against the checksums the
Containerfile pins. It downloads about 420 MB (the base image 43 MB, Debian's packages 192 MB,
Python's 61 MB, Node, bun and Deno about 120 MB) and takes about 1.5 GB on disk; it built in a
minute here. Settings shows the build as it goes, and what the image has. To build it by hand
instead:

```bash
podman build -t localhost/nektar-sandbox:2 deploy/sandbox
```

Nektar finds `podman` on PATH, or where `NEKTAR_PODMAN` says, and `git` on PATH.

The run tool takes `python`, `bash`, `node`, `bun` or `deno`. Node, bun and Deno run the code as an
ES module from `/work/run`, an in-memory folder, with top-level `await`; TypeScript too (Node only
erasable syntax: no enums or namespaces). bun runs with auto-install off, and Deno with every
permission (the container is the boundary) and `--cached-only`. The reply's step names both:
"Ran JavaScript with Node", "Ran TypeScript with Deno".

## Git repositories

The sandbox can't download anything, and that is on purpose: code the model runs may have been
talked into anything by a page or a file it read, and with no network it can't send the chat's
files anywhere. So to read a repository's code, the model asks Nektar to clone it, with the
`clone_repo` tool (a URL, and a branch or tag if it wants one). Nektar's server runs `git clone`
itself, and the code finds the repository read-only in `/work/in/repos/<name>`. The reply shows a
step for it: "Cloned owner/repo at abc1234, 4.2 MB", or why it couldn't.

What it clones is kept to little:

- https URLs only, on github.com, gitlab.com, or a git host of the user's own that Settings →
  Advanced tool calling lists, one a line, as `host` or `host:port` (a name or an address). One
  listed with a port is that port alone, 443 included; one without a port is the host on any. Anything else is refused before anything is asked of the
  network, and the model is told which hosts it may use. Nothing on the user's network is allowed
  unless it is listed: a git server there that lets anyone clone (a NAS's, a Gitea) shouldn't be
  open to a page the model read, and what the model read there could leave through its web tools.
- Public repositories only. Git runs with none of this machine's config, so no credential helper,
  token or `.netrc` is used, and it may not ask for a password: a private repository fails as one
  that doesn't exist. A URL with a user name or password in it is refused.
- The last commit only (`--depth 1`), with no submodules, no LFS files and no redirects elsewhere.
  Symbolic links are checked out as plain files, so none points at this machine's files.
- At most 200 MB on disk, history included, and two minutes. `NEKTAR_CLONE_MB` sets another size.
  A clone that gets less than 1 kB a second for 110 seconds gives up, even if the server that
  started it has stopped; one left half made is removed when the server starts again.
- Three clones an answer that reach the network. A call refused before that doesn't count.

A host of the user's own with a certificate of its own can be trusted by naming its CA
certificate in `NEKTAR_GIT_CA`. It is used in place of the system's, for clones from the listed
hosts only: GitHub's and GitLab's are always checked against the system's.

A conversation's repositories are kept with it, in `repos/<conversation>` in Nektar's data folder,
so its later replies find them without cloning again; they are deleted with the conversation.
Cloning the same URL again fetches it afresh. A fork gets the conversation's repositories, as
hard links, so the copy costs little. An imported conversation has none: the model is told that
a repository its earlier replies cloned isn't there, and to clone it again. A clone or a run the
user stops shows as stopped.
