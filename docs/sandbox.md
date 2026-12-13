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

Nektar finds `podman` on PATH, or where `NEKTAR_PODMAN` says, and `git` on PATH.

## Git repositories

The sandbox can't download anything, and that is on purpose: code the model runs may have been
talked into anything by a page or a file it read, and with no network it can't send the chat's
files anywhere. So to read a repository's code, the model asks Nektar to clone it, with the
`clone_repo` tool (a URL, and a branch or tag if it wants one). Nektar's server runs `git clone`
itself, and the code finds the repository read-only in `/work/in/repos/<name>`. The reply shows a
step for it: "Cloned owner/repo at abc1234, 4.2 MB", or why it couldn't.

What it clones is kept to little:

- https URLs only, on github.com, gitlab.com, or the user's own network: `localhost`, private
  addresses (10.x, 172.16–31.x, 192.168.x, link-local), Tailscale's 100.64.0.0/10, and `.local`
  names. Anything else is refused before anything is asked of the network.
- Public repositories only. Git runs with none of this machine's config, so no credential helper,
  token or `.netrc` is used, and it may not ask for a password: a private repository fails as one
  that doesn't exist. A URL with a user name or password in it is refused.
- The last commit only (`--depth 1`), with no submodules, no LFS files and no redirects elsewhere.
  Symbolic links are checked out as plain files, so none points at this machine's files.
- At most 200 MB on disk, history included, and two minutes. `NEKTAR_CLONE_MB` sets another size.

A server on the user's own network with a certificate of its own can be trusted by naming its CA
certificate in `NEKTAR_GIT_CA`. It is used in place of the system's, for clones from that
network only: GitHub's and GitLab's are always checked against the system's.

A conversation's repositories are kept with it, in `repos/<conversation>` in Nektar's data folder,
so its later replies find them without cloning again; they are deleted with the conversation.
Cloning the same URL again fetches it afresh. A forked conversation starts without them.
