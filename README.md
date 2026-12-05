# nektar

A lightweight browser chat front end for models running on
[FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) (`flm serve`) on AMD Ryzen AI NPUs.

One page (`nektar/index.html`, no build step) and one small server (Python's standard library
only), so it stays light next to a large model that already fills most of the machine's memory.
The server serves the page and passes the API calls through to `flm serve`, so the page and the
API share one origin and FLM needs no CORS settings.

nektar is a fork of the chat UI of [colibri](https://github.com/JustVugg/colibri) (Apache-2.0),
trimmed of colibri's inference engines, model downloader and agent launcher. See
[NOTICE](NOTICE).

> **Status: early work in progress.** The repository has been trimmed to the UI, but the page
> is still colibri's (Italian source text, colibri-only views) and the server does not yet
> translate between the page and FLM. Until it does, use the `flm_colibri_shim.py` adapter
> between the two.

## Run

```bash
flm serve <model tag>                      # FastFlowLM on 127.0.0.1:52625
python3 -m nektar                          # the page on http://127.0.0.1:8790
```

Options:

| Option | Default | What it does |
|---|---|---|
| `--backend URL` | `http://127.0.0.1:52625` (`NEKTAR_BACKEND`) | where `flm serve` listens |
| `--port N`, `--host H` | `8790`, `127.0.0.1` | where the page is served |
| `--searx URL` | DuckDuckGo (`NEKTAR_SEARX`) | a SearXNG instance for the chat's web search |
| `--allowed-host NAME` | none (`NEKTAR_ALLOWED_HOSTS`) | another Host name the API paths accept, for a reverse proxy or tunnel |
| `--allow-remote-ui` | off (`NEKTAR_ALLOW_REMOTE_UI=1`) | let other machines use the web search and document reader routes |

## What it does

- **Chat**: streaming, the model's reasoning in its own collapsible block, Markdown, LaTeX
  math, copy, regenerate and continue, conversations kept in the browser. HTML code blocks open
  as a page in a side panel.
- **Pictures**: images attached to a message, for models that read them.
- **Documents**: PDF, Word, OpenDocument, PowerPoint, HTML and text files read into the message
  (`docs.py`). A PDF needs PyMuPDF or pypdf installed; with PyMuPDF, scanned pages come as
  pictures.
- **Web search**: the model can search and read pages before it answers (`web.py`): SearXNG
  with `--searx`, else DuckDuckGo's HTML results.
- **Monitor and Profiling**: the turn in flight, memory and CPU, and where each turn's time went.
- **Responses API**: `/v1/responses` translated to chat completions (`responses_shim.py`), for
  agents such as Codex that speak only that API.

## Security

While the server listens on this machine only (the default), the API paths answer only a
request whose `Host` names this machine, so a page on another site cannot reach `flm serve`
through a name it re-points here. A request that carries an `Origin` from another site is
refused. The page-only routes (`/web/`, `/doc/extract`) also check the caller's address, the
page's own request header and its `Origin`, and answer only callers on this machine unless
`--allow-remote-ui` is set.

## License

Apache-2.0, see [LICENSE](LICENSE). Third-party components are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
