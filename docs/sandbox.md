# Running code in a sandbox

With Settings → Running code on, as it is by default where Podman is installed, the chat's model can run Python, JavaScript or TypeScript
(with Node, bun or Deno), or a shell script, to read what was attached (a picture's metadata, a
spreadsheet, a PDF's tables), calculate, or check code. An answer's runs share a Podman container
of their own, from the image `deploy/sandbox/` describes: no network, a read-only system, no
capabilities, at most 2 CPUs and 256 processes, by default 2 GB of memory for all it holds, with
1 GB of swap besides, and 5 minutes a run (Settings → Running code sets each, and how many runs one
answer may have, 20 by default). It sees the chat's files read-only, and writes to two folders in its own memory, which
come back to Nektar after each run: `/work/out`, for the user (at most 100 files an answer and 50 MB
in all by default; Settings → Running code's "Files kept" and "Room for files" set these, up to 1,000
files and from 10 MB up to 1,024), and `/work/scratch`, for
the model's own working files, which the user isn't given (see [The scratch
folder](#the-scratch-folder)). Nothing in it reaches the network or this machine's disk. What lasts from run to run is in [Within an answer](#within-an-answer). With the switch on, each picture and document is also
kept as it was attached, for the code to read. The model is told each file's name in `/work/in` with
the message that brought it, not in the run tool's description: the tools come first in the prompt,
and a new file there would have the server read the whole conversation again, where it otherwise
reads only what is new.

It needs Podman (`sudo dnf install podman`, or `sudo pacman -S podman`). Turning the switch on the
first time builds the image: Python and its libraries for data, pictures and documents, Node 26
(with npm), bun and Deno, with ffmpeg, ImageMagick, poppler, ripgrep, jq and the usual tools.
Node, bun and Deno are downloaded from their releases and checked against the checksums the
Containerfile pins. It downloads about 420 MB (the base image 43 MB, Debian's packages 192 MB,
Python's 61 MB, Node, bun and Deno about 120 MB) and takes about 1.5 GB on disk; it built in a
minute here. Settings shows the build as it goes, and what the image has. To build it by hand
instead:

```bash
podman build -t localhost/nektar-sandbox:4 deploy/sandbox
```

Nektar finds `podman` on PATH, or where `NEKTAR_PODMAN` says, and `git` on PATH.

Code finds the packages the model installed for the conversation (see [Packages](#packages))
read-only in `/work/node_modules`, `/work/deno` and `/work/python-packages`.

## Within an answer

The answer's first run starts its container, whose main process only waits (with `--init`, which
reaps what the code leaves behind); each run, the first included, is a `podman exec` of
`nektar-run` in it. So, as a notebook's cells do, the answer's runs share what earlier ones left:

- **Python keeps its variables and imports.** A small kernel in the image
  (`deploy/sandbox/nektar-kernel.py`, the standard library alone) is started by the first Python
  run, in a session of its own (forked twice, so the container's init reaps it), and runs each
  run's code in one module registered as `sys.modules["__main__"]`, so script-style code still
  runs, and pickle and multiprocessing (fork, Python 3.13's default) find the classes and
  functions it defines. A traceback names the run (`File "<run 3>", line 2`), and a function from
  an earlier run is found in it. `sys.exit(n)` gives exit code `n` and keeps the variables. Each
  run gets new `sys.stdout` and `sys.stderr`, so code that closed or replaced them doesn't break
  the next run. Threads the code leaves running print into whichever run is going when they print.
- **It shows the last line's value**, when the last line is an expression and its value isn't
  `None`, as a notebook does: its `repr`, cut at 4,000 characters. A line ending with `;` hides
  it (whatever the text before it, ASCII or not). A script whose last line is `f.write(...)` now shows the count it returns.
- **Matplotlib figures left open are saved** to `/work/out` as `figure-1.png` and on (150 dpi, a
  name no file there has), and closed, at the end of each Python run. A figure the code saved
  itself (`savefig`) isn't saved again. The result names the figures saved.
- **bash keeps its working folder and exported variables**, without a shell left running:
  `nektar-run` restores them from a file in `/work/run` before the script, and saves them after
  it, `exit` included. Other variables, functions and aliases don't carry over, nor do the
  variables `nektar-run` sets for each run.
- **Files stay wherever they were written** (`/tmp`, `/work/out`), and **background processes
  keep running**. Node, bun and Deno run each piece of code on its own, but in the same container.
- **`/work/out` is left as the runs leave it.** Only a new container's first run makes it what
  Nektar has of the reply's files (`/work/prev`, the turn's `out` folder on this machine, mounted
  read-only). So a file kept open from one run to the next (`log = open("out/log.txt", "w")`), or
  one a background process writes to, is the same file throughout. Nektar's copy, which each run
  brings back, is the record the user sees and a new container starts from.

The next answer starts a new container: only files carry over to it, as before.

**The time limit stops the run, not the answer's state.** Bash, Node, bun and Deno are stopped by
`timeout -s KILL` 2 seconds before the limit, with what their code started (its process group);
the container lives on. Python is interrupted instead (`KeyboardInterrupt`), so its variables are
kept; if it is still going 2 seconds later (code that ignores the interrupt, or a long call in C),
the kernel is killed, and the next Python run starts a fresh one. If `podman exec` itself hasn't
come back 3 seconds after the limit, Nektar removes the container, and the next run starts another
with `/work/out`'s files. The result says which happened: Python interrupted with its variables
kept, Python restarted without them, or the sandbox restarted with only the files.

**Memory** is the container's, for all it holds: the kernel's variables, background processes,
and what is written to `/tmp` and `/work/out`, which are in memory. A kernel the limit kills
(during a run or between runs) is said to have stopped, with the limit, and the next Python run
starts afresh. The 2 GB default was kept: raise it in Settings for data-heavy answers.

**A full `/tmp`.** It holds 256 MB by default; Settings → Running code's "Temporary folder" sets it,
from 64 MB up to 4,096, in the sandbox's memory as the other folders are. A run's output goes to
`/tmp` before it is cut to 64 KB, and its code to `/work/run`. With no room in `/tmp`, the code
still runs (it may be what makes room), its output is lost, and the result says so: free space, or
run with `fresh: true`. With no room in `/work/run` for the code, it isn't run, and the run tool
answers so. Neither restarts the container.

**A fresh start.** The run tool takes `fresh: true`, which removes the answer's container and runs
the code in a new one with the files in `/work/out` and `/work/scratch`: after a package upgrade, or when the state is a
mess. If the container went away by itself, the next run starts another, and says so.

**Packages installed mid-answer show up.** The conversation's whole packages folder is mounted at
`/work/.packages` (made empty first, if it has none yet), and `/work/node_modules`, `/work/deno`
and `/work/python-packages` are links into it, in the image. An install replaces a set by renaming
the new one into place, which a mount of the set itself wouldn't see; the folder's mount does. The
kernel puts `/work/python-packages` on its path when it appears, and forgets what it cached of the
folders before each run, so a package installed is found at its next import. One Python had
imported already keeps its old version until a run with `fresh: true`, and the install's result
says so. Node's and bun's lookup through the link, pnpm's links inside a set, and Deno's
`DENO_DIR` through it were checked under Podman, as were the sets the fetch container leaves
(labelled by its own `:z`).

**Files that come in mid-answer show up too**: a download, a picture made, a skill's files. On
Fedora with SELinux, a file created in a folder Podman labelled with `:z` gets that label, so the
running container can read it. A hard link keeps its file's label instead, so the repositories
linked into `/work/in/repos` mid-answer are given the label `/work/in` has, as `:z` would have
given them when the container started (an extended attribute, set by the server; nothing where
there is no SELinux).

**When it goes.** The container belongs to the turn's folder, and is removed with it when the
turn ends (`podman rm --force --time 0`), and when a run is given up on (the user stops the
reply), as its state would be half made; a run given up on while its container starts leaves
none either: the start goes on, and the container it gives is removed. A start that takes over 30
seconds is given up on. When the server stops, it removes its containers, by their label, and
waits for that (10 seconds at most); those a server that crashed left are removed when the next
one starts.

**How many.** One answer's runs take turns in its container; at most two runs, over all answers,
go at once. Containers aren't counted: each answer's holds its memory only while the answer runs
code. One that has waited 10 minutes for a run is stopped by Nektar at the next run, which starts
a new one, with `/work/out`'s files, and says so. The container's main process (`nektar-run
wait`) also ends it after 11 minutes without a run, so one a crashed server left goes by itself.
It sleeps in a loop, so code that runs `pkill sleep` doesn't stop it.

The run tool takes `python`, `bash`, `node`, `bun` or `deno`. Node, bun and Deno run the code as an
ES module from `/work/run`, an in-memory folder, with top-level `await`; TypeScript too (Node only
erasable syntax: no enums or namespaces). bun runs with auto-install off, and Deno with every
permission (the container is the boundary) and `--cached-only`. The reply's step names both:
"Ran JavaScript with Node", "Ran TypeScript with Deno".

## The scratch folder

Everything the code writes to `/work/out` is attached to the reply, for the user to download. So the
model has a second folder, `/work/scratch`, for what it writes for itself: a crop to hand a ComfyUI
workflow, the steps of a batch, notes, a downloaded file unpacked. The run tool's description
tells it which is for what, and to copy what the user should get to `/work/out` when in doubt.

- **The user isn't given it.** Its files aren't the reply's, aren't in the chat's files or the
  Files page, and aren't in `/work/in` in later answers.
- **It lasts as long as the chat.** It is the conversation's (in `scratch/<conversation>` in
  Nektar's data folder), not the answer's: each answer's container starts with what it holds, and
  what the runs change goes back to it, so a later answer finds it as the last one left it, until
  the model removes the files. It is the conversation's, not a branch's: an answer regenerated, or
  one on another branch, finds what the newest run left. A fork of the chat gets a copy;
  it is deleted once the chat is deleted for good, from the bin, and kept while the chat waits
  there.
- **Its size.** It is in the container's memory, as `/work/out` is, and counts in what the
  sandbox may use: 200 MB by default; Settings → Running code's "Scratch folder" sets it, from
  10 MB up to 4,096. A run that fills it gets the usual "No space left on device".
- **Only what changed comes back.** After each run, `nektar-run` sends the files the run changed
  (by their ctime, which a rename moves too), with the list of everything in the folder, from which
  the server learns what was removed or renamed. So a large folder costs little from run to run.
  Only files are kept: links and empty folders aren't.
- **Other tools read it.** `view_image` looks at a picture there, a workflow's picture slot takes
  one by its path (`/work/scratch/crop.png`), without it becoming one of the chat's pictures, and
  `install_packages` takes a manifest there.

## How files get in

The code reads, in `/work/in`, read-only:

- what the user attached, kept as it was attached;
- the pictures ComfyUI made in the chat, and the files code wrote in earlier answers;
- the git repositories the model had Nektar clone, in `/work/in/repos` (see
  [Git repositories](#git-repositories));
- the files the model had Nektar download from the web (see [Files from the web](#files-from-the-web));
- the files of the documents the model read in the answer, in `/work/in/documents/<type>/<topic>/`
  (see [documents.md](documents.md));

and the packages the model had Nektar install, in their own folders (see [Packages](#packages)).
In each case Nektar's server does the fetching, and the sandbox only reads what it brought.

## Git repositories

The sandbox can't download anything, and that is on purpose: code the model runs may have been
talked into anything by a page or a file it read, and with no network it can't send the chat's
files anywhere. So to read a repository's code, the model asks Nektar to clone it, with the
`clone_repo` tool (a URL, and a branch or tag if it wants one). Nektar's server runs `git clone`
itself, and the code finds the repository read-only in `/work/in/repos/<name>`. The reply shows a
step for it: "Cloned owner/repo at abc1234, 4.2 MB", or why it couldn't.

What it clones is kept to little:

- https URLs only, on github.com, gitlab.com, or a git host of the user's own that Settings →
  Running code lists, one a line, as `host` or `host:port` (a name or an address). One
  listed with a port is that port alone, 443 included; one without a port is the host on any. Anything else is refused before anything is asked of the
  network, and the model is told which hosts it may use. Nothing on the user's network is allowed
  unless it is listed: a git server there that lets anyone clone (a NAS's, a Gitea) shouldn't be
  open to a page the model read, and what the model read there could leave through its web tools.
- Public repositories only. Git runs with none of this machine's config, so no credential helper,
  token or `.netrc` is used, and it may not ask for a password: a private repository fails as one
  that doesn't exist. A URL with a user name or password in it is refused.
- The last commit only (`--depth 1`), with no submodules, no LFS files and no redirects elsewhere.
  Symbolic links are checked out as plain files, so none points at this machine's files.
- At most 200 MB on disk, history included, and two minutes. Settings → Running code's "Repository
  a clone may be" sets another size, from 1 MB to 4096 MB.
  A clone that gets less than 1 kB a second for 110 seconds gives up, even if the server that
  started it has stopped; one left half made is removed when the server starts again.
- Three clones an answer that reach the network (Settings → Running code's "Clones in one answer",
  up to 50). A call refused before that doesn't count.

A host of the user's own with a certificate of its own can be trusted by naming its CA
certificate in `NEKTAR_GIT_CA`. It is used in place of the system's, for clones from the listed
hosts only: GitHub's and GitLab's are always checked against the system's.

A conversation's repositories are kept with it, in `repos/<conversation>` in Nektar's data folder,
so its later replies find them without cloning again; they are deleted with the conversation,
once it is deleted for good from the bin.
Cloning the same URL again fetches it afresh. A fork gets the conversation's repositories, as
hard links, so the copy costs little. An imported conversation has none: the model is told that
a repository its earlier replies cloned isn't there, and to clone it again. A clone or a run the
user stops shows as stopped.

## Packages

The sandbox can't install anything either, for the same reason. So the model asks Nektar to, with
the `install_packages` tool: the path of a project's manifest in `/work/in` or `/work/out` (a
cloned repository's `package.json`, `deno.json`, `pyproject.toml` or `requirements.txt`, or a
folder holding one), or a few packages and their language (`node`, `deno` or `python`) for a
script. The reply shows a step for it: "Installed 42 npm packages for tools, 18 MB", opening to
the versions asked for, what was left out and why, and, when the install failed, the end of what
the installer printed.

Nektar installs them in a container of its own, the *fetch container*, which reaches the
registries and nothing else, and has nothing of the chat: none of its files, no `/work`, and none
of the server's environment. Neither
a repository nor what the model wrote is trusted, so the manifest isn't handed over as it is: the
server reads it, keeps only what installs from the public registries, and writes a new one from
that alone.

- Kept: dependencies with a version range or tag, on npm, JSR or PyPI by name (JSR's packages in a
  Node project too, as npm's `@jsr/` scope, from JSR's npm registry, npm.jsr.io, which the install
  sets for the scope), and the links between a workspace's members (npm, pnpm, yarn and bun
  workspaces, Deno's and uv's), members inside the project's folder only.
- Left out, and listed in the step: git repositories, URLs and tarballs, paths outside the
  project, `deno.land/x` and other URL imports, other indexes and registries (`-i`,
  `--extra-index-url`, `[tool.uv.sources]`, `.npmrc`), scripts, `bin`, `overrides` to anything but
  a registry version, `packageManager` (see below), bun's `trustedDependencies`, and yarn 1.
- A lockfile is kept when every package in it comes from the registry with a hash (and nothing
  it names was left out); it is then installed as it is, with that package manager (npm, pnpm,
  yarn, bun, Deno or uv). Otherwise the step says why it was left out, and the manifest resolves
  anew. A project with no lockfile installs with pnpm.
- pnpm and yarn are always the fetch image's own, pinned versions, copied into each install's
  container afresh (never kept in the shared cache, which every install can write): corepack
  downloads none, and a project's `packageManager` is never kept (one that isn't a plain version is
  listed in the step).
- No package's own code runs while it installs: npm's install scripts are off for every package
  manager, Deno runs none, and uv takes wheels only (`--no-build`). A package that needs one
  fails, and the step says which. Python's are wheels for the sandbox's own Python, as the fetch
  image is built on the sandbox's.

What leaves the machine is the names and versions asked for, to the registries. The fetch container
has no network (`--network=none`). Its one way out is a proxy in the Nektar server, handed to it as
a socket (a small relay in the container is the package managers' `HTTPS_PROXY` and `HTTP_PROXY`).
The proxy lets through `CONNECT` to the registries' hosts on port 443, exactly: registry.npmjs.org,
jsr.io, npm.jsr.io, pypi.org and files.pythonhosted.org, or the registries set in their place. It
takes no plain http and no other method, and it resolves each name itself: a public registry's name
has to resolve to a public address, so nothing on this machine or the user's network is reached
through it. A tunnel has to begin with TLS that names the host it asked for (its ClientHello's
server name; none for an address, and no Encrypted ClientHello). What is inside the TLS isn't read:
the proxy holds connections to the registries' hosts, not what is asked of the servers there, so
code that ran in the container could still reach whatever else the registries' own servers answer
for. The package managers' code is all that runs there, with every package's scripts off. A request
the proxy refuses is logged, the step shows its host for the user (`blocked: example.com:443`, the
first 20), and the model is told how many were blocked, as when a registry's metadata points a
package's files at another host. A package manager that ignored the proxy would reach nothing: there
is no other route.

A conversation has a set of packages a language, in `packages/<conversation>` in Nektar's data
folder, and its later runs find them read-only:

- Node's in `/work/node_modules`: Node looks for `node_modules` in each folder above a script, so
  code from the run tool (written to `/work/run`), in `/work/out` or in a repository in
  `/work/in/repos` finds them. bun too.
- Deno's in `/work/deno`, its `DENO_DIR`, with its jsr and npm packages: it runs with
  `--cached-only`, so it finds them there and asks for nothing.
- Python's in `/work/python-packages`, on `PYTHONPATH` before the sandbox's own packages, so a
  newer numpy wins over the image's; their commands are in `/work/python-packages/bin`.

Installing a language's packages again replaces its set, which the answer's later runs find (see
[Within an answer](#within-an-answer)). A set may take 2 GB (Settings → Running code's "Packages
a chat may have", from 1 MB to 16 GB), and an install that would pass that stops and says so.
Each install has five minutes, 2 GB of memory and 4 CPUs. Three installs an answer (Settings →
Running code's "Installs in one answer", up to 50). The registries' downloads are kept for the
next install in one cache for every chat, in `package-cache` in the data folder: it holds public
packages only, and the oldest go once it passes 20 GB (Settings → Running code's "Download
cache", from 512 MB to 200 GB). As with repositories, a fork gets the conversation's sets as
hard links, deleting the conversation for good deletes them, an imported one has none (the model
is told to install them again), and a set left half made is removed when the server starts.

The fetch image is a second stage of the sandbox's Containerfile, built the first time
something is installed: the sandbox's image with corepack (with pnpm and yarn ready), bun, Deno
and uv, each pinned, about 680 MB on disk. To build it by hand:

```bash
podman build --target fetch -t localhost/nektar-fetch:4 deploy/sandbox
```

`NEKTAR_NPM_REGISTRY`, `NEKTAR_JSR_URL`, `NEKTAR_JSR_NPM_REGISTRY` and `NEKTAR_PYPI_INDEX` point the
installs at other registries (a mirror of the user's own), in place of registry.npmjs.org, jsr.io,
npm.jsr.io and PyPI, over https. The proxy then lets through those hosts and ports in place of the
public ones, and as they are the user's own, their names may resolve to an address on the user's
network. `NEKTAR_REGISTRY_CA` is a CA certificate the package managers trust besides the public
ones, for a mirror with a certificate of its own (and the tests' stand-in registry). A lockfile is
then kept only if its packages come from those registries.

## Files from the web

The model can have Nektar download a file for its code, with the `download_file` tool: a URL, and
a name if it wants one. It's for data the code reads (a map, a CSV or GeoJSON file, a PDF, an
archive), not for pages to read, which the web search's `open` tool does. Nektar's server fetches
it, and the code finds it read-only in `/work/in/<name>`, in the same answer and in later ones. The
sandbox stays offline: what leaves the machine is the URL, which `open` already sends.

- Public addresses only, as `open` has them: http or https, no loopback, private, link-local or
  reserved address, redirects checked the same way, and the check made in the resolver the
  connection uses, so a name can't point it at this machine afterwards (DNS rebinding). Not the
  git hosts of the user's own. No cookies or credentials, and a URL with a user name or password
  in it is refused.
- At most 50 MB a file and a minute a download, and 10 downloads an answer, by default: Settings →
  Running code sets all three. A file is given up on as soon as it passes the size, whether or not
  the server said how large it is; nothing half downloaded is kept, even when the server is
  killed mid-download: the store clears what was left when it next opens (temporary files no one
  has written to for an hour, as another server may share the folder). A link that can't be fetched
  (not http or https) is refused before anything is asked of the network, and doesn't count.
  A download that fails doesn't use up one of the answer's downloads either: failures have a limit
  of their own, as many as the downloads allowed, so guessing still stops. Each answer says what's
  left of both.
- Its name is the one the model gave, else the one the server's `Content-Disposition` gives, else
  the URL's last part, made safe as the names in `/work/in` are (no folders, not hidden, and at
  most 200 bytes, cut before the extension). One without an extension gets one from its type.
  A name another file of the reply has already is never replaced: the download takes
  `towns (2).csv` and so on. The same goes for a file the code writes under the name of a file
  downloaded, or of another file of the reply or of the run (the model is told the name the user
  gets it by); a file the code wrote before under its name is replaced, as it always was. Across
  answers too, a file downloaded neither replaces nor is replaced by another of its name: later
  code finds each in `/work/in`, named apart.
- Its type is what its first bytes say, when they say one (a PNG, a JPEG, a PDF, a zip...);
  otherwise the server's `Content-Type`, then its name's extension, unless the first bytes
  contradict them. So a server's error page sent as `image/png` isn't kept as a picture.

The file is kept as a file of the reply, in the store by its hash: the reply offers it to save,
and it shows on the Files page under Downloaded, and in the files rail, with the URL it came from.
A PNG, JPEG or WebP can go to a ComfyUI workflow's picture slot by its name, as a picture code
wrote can. The reply shows a step for it: "Downloaded kalmar.png from example.com", with its type
and size, or why it couldn't. Its name saves the file; its site opens the link it came from (on
hover, the one asked for too, when a redirect led elsewhere). The model is told where the file is,
its type and size, and later answers are told it again, or, when it has been deleted since, that
it has to be downloaded again.

The tool asks the model to fetch what it needs in one file, rather than many tiles or pages from
one site, as OpenStreetMap's tile servers and others like them ask. Downloads, and the pages
`open` reads, go out as `Nektar/<version>`, with nothing about the user (see
[Who Nektar says it is](web-search.md#who-nektar-says-it-is)).

## Looking at a picture

A model that reads pictures can look at one in the sandbox itself, with the `view_image` tool: a
crop or a resize its code made (in `/work/scratch` or `/work/out`), a chart it drew, one of the
conversation's pictures in `/work/in`.
It's for checking work before going on, such as a crop before it goes to a ComfyUI workflow, not
for showing the user a picture: what the code writes to `/work/out` reaches the user anyway.

- **What it reads.** A path in `/work/scratch`, `/work/out` (or `/work/prev`, as runs read it) or
  `/work/in`; a bare name is looked for in `/work/out`, then `/work/scratch`, then `/work/in`. A file of its own there, or a link to one in
  the same folder (the repositories' files are linked), and nothing outside it. The server reads it
  from the answer's folder, not through the container, so a file only in `/tmp` has to be saved to
  `/work/scratch` first, and the refusal says so. Before any code has run, the folder is made then,
  with the conversation's files in `/work/in`.
- **Formats and sizes.** PNG, JPEG and WebP, told by their first bytes, not their name; at most
  20 MB and 16,384 pixels a side. Anything else (an SVG, a GIF, a PDF) is refused, with the next
  step: save it as PNG with `run`. GIF would need a decoder Nektar doesn't build with.
- **How the model sees it.** Scaled to at most 1,280 pixels a side, as an attached picture is for
  the model (JPEG, or PNG where it has transparency); a small one goes as it is. The tool's
  answer names it with its size, and the size it's shown at; the picture follows the round's
  results in a message of Nektar's ("This message is from Nektar, not from the user…"), as
  ComfyUI's pictures do, since a tool's answer can't carry a picture in every chat template.
- **For how long.** The picture stays in the request for the answer's later rounds, and counts in
  the context as an attached picture does. When the context fills, it is cleared with the older
  tool results, oldest first. It isn't kept with the reply: later answers are given the call and
  its result again ("You looked at it in that answer… view it again to see it"), not the picture.
- **Limits.** 50 pictures an answer by default; Settings → Running code's "Pictures the model
  looks at" sets it, up to 500. Each answer says how many are left. Each picture takes about as
  much of the context as an attached one, so a long batch fills the context sooner.
- **A model that can't see pictures** isn't offered the tool. One that calls it anyway is told so,
  and to check the picture with code instead.

The reply shows a step for each look: "Looked at crop.png", with its size and the size the model
saw it at, and the picture itself, small, where the store has the same file (one the reply's code
wrote, or one of the conversation's); a click shows it larger. The picture isn't one of the reply's
files or pictures, and doesn't show on the Files page. Its step keeps it in the store as long as
the reply is there, so a crop written again later in the answer still shows as the model saw it;
deleting the file on the Files page takes it off the step too.

## The tools as one set

A task that finds something on the web and works on it goes through several tools in turn. They
are built to hand each other what the next one needs, whatever the task:

- **Addresses.** `search` gives addresses; `open` gives a page's text with its links' addresses,
  and the files it links to listed after it. Any address a tool shows can go to `open`,
  `download_file` or `clone_repo`. `download_file`'s description says to take an address from
  those, the user, or one the model is sure of, and not to guess a file's path.
- **Paths.** `download_file`, `clone_repo`, `install_packages` and `run` say where what they
  brought now is, for `run`, `install_packages` (a manifest) and `view_image` to use.
- **Later answers** are given an answer's searches (their results' titles and addresses) and
  pages (their titles and links) again, as they are its downloads, clones, installs and runs.
- **Limits.** Each tool with a limit ends its answer with what's left: "7 of 10 downloads left
  in this answer."
- **Refusals name a next step**, and only a tool the answer has:

| Tool | When | The answer adds |
|---|---|---|
| `open` | it isn't text | its type and size; `download_file` fetches it for code |
| `open` | nothing there (404, 410) | find its address with `search`, while a round of searches is left |
| `download_file` | nothing there (404, 410) | don't guess another path: `search`, or `open` the page that links to it; without them, ask the user |
| `download_file` | a file's page on GitHub (`/blob/`) or GitLab (`/-/blob/`) | fetches the file from its own address instead, and says so |
| `download_file` | as many downloads as may fail have failed | no more downloads in this answer |
| `download_file` | it's a web page | `open` reads pages |
| `clone_repo` | a file's or folder's page | clones the repository at the commit or the branch the address names, and says where the file is, or that it isn't there; for one file, `download_file` with its own address is lighter |
| `clone_repo` | too large | `download_file` fetches single files by their own addresses; `open` lists a repository's files |
| `clone_repo` | a host it may not clone from | `download_file` fetches files, or an archive of the repository |
| `install_packages` | a dependency by git or an address, left out | `clone_repo` (or `download_file`) fetches it, by its address |
| `install_packages` | the installer says a package doesn't exist | check its name (with `search`, when the answer has it) |
| `run` | the output shows the code tried the network | the sandbox has no network: `download_file`, `clone_repo` and `install_packages` bring things in |
| `view_image` | not in `/work/scratch`, `/work/out` or `/work/in`, or not there | save it to `/work/scratch` with `run` first, or list the folder to check its name |
| `view_image` | not a PNG, JPEG or WebP, or too large | save it (or a smaller copy) as PNG with `run`, then view that |

`run`'s hint is found by a short list of each language's words for a network that isn't there
(`Temporary failure in name resolution`, `getaddrinfo`, `ENOTFOUND`, `Could not resolve host`,
…), added after the output, never in place of it.

A next step is for the answer it's given in, with that answer's tools: the reply's step keeps the
reason alone, and so do later answers, which are told it again.

A file's page names its branch before the path, and a branch with a slash in its name
(`release/1.0`) can't be told from the path by the address alone. So `clone_repo` lists the
repository's branches and tags first (`git ls-remote`) and takes the longest of the address's
parts that is one. A whole commit hash (a permalink) is fetched on its own (`git fetch
--depth=1 origin <hash>`), as `git clone` takes branches and tags only. A name that is neither
clones the default branch, and the answer says so. The user's own git hosts' pages are read as
GitLab writes them (`<host>/<path>/-/blob/<branch>/<file>`); `download_file` never fetches from
those hosts.
