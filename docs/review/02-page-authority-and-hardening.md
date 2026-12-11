# 2. Security: the page's authority, and what backs it up

Read with the stated threat model in mind: one user, their own machines, a trusted network. Under
that model nothing here is an emergency. The findings are ordered by how much damage one slip
elsewhere would do.

## What already holds up

These were checked and need no change:

- **Cross-site requests.** `guards.rs` refuses API calls under a foreign `Host` (DNS rebinding) and
  state changes from a foreign `Origin`. Page-only routes also need the exact `host:port`, and
  changes need the `X-Nektar-UI` header, which another site can't send without a preflight the
  server never grants. Integration tests cover the refusals.
- **The model fetching pages.** `web.rs` allows only public addresses, checks them in the resolver
  the connection uses, checks every redirect, and bypasses proxies. A page the model asks for
  can't reach this machine or the LAN.
- **The sandbox.** Podman runs with `--network=none --read-only --cap-drop=all
  --security-opt no-new-privileges --userns=keep-id`, 1 GB of memory, 256 processes, inputs
  mounted read-only. The opt-in test `real_sandbox_runs_code_shut_off_from_the_network_and_the_machine`
  passes against the real image on this machine.
- **Stored files.** Anything that isn't a known picture type is served with
  `Content-Disposition: attachment`, `Content-Security-Policy: sandbox` and `nosniff`
  (`store_routes.rs` line 391), so an uploaded or model-written HTML or SVG file can't run on the
  page's origin. Hashes are validated before they become paths.
- **The reply preview.** The iframe is `sandbox="allow-scripts"` without `allow-same-origin`, so
  a model-written page has no origin, no cookies and no readable API.
- **The desktop shell.** The page gets two Tauri commands and nothing else; navigation is pinned
  to the server's origin; links open in the system browser; only `http`, `https` and `mailto`.
- **Downloads.** Hugging Face file names are reduced to their last segment, dotfiles are refused,
  and checksums are verified. The remote API's key is written with mode `0600`.
- **Markdown.** `markdown.ts` escapes everything before it adds markup, and links must start with
  `http://` or `https://`.

## 1. The page's authority is the user's shell

**Gain:** high. **Effort:** small for the first step.

`POST /llama/serve/settings` accepts `command` (the program to run as `llama-server`) and
`extra_args`; `POST /flm/serve/settings` accepts `extra_args`. A restart then runs them
(`llama_serve.rs` line 306). So whoever can make a page request can run any program as the user.

What stands between a caller and that:

- **On loopback:** being on the machine and sending `X-Nektar-UI: 1` with a JSON content type.
  Any local process qualifies: another user's account, a container with host networking, a
  sandboxed desktop app with network access. There is no secret. (The session cookie in
  `page.rs` exists only to stand in for FLM's API key, and any local process can fetch it from
  `/` anyway.)
- **Behind the proxy (`--allow-host`):** being able to reach Caddy. Every proxied request arrives
  from loopback, so `peer_is_local` is true for all of them. `docs/phone.md` says so plainly:
  the tailnet is the login.
- **In the browser:** nothing more. Script running on the page's origin has the page's authority,
  which is why finding 2 matters.

For a single-user laptop this is a reasonable trade. It becomes a real exposure on a machine with
other accounts, on a tailnet shared with other people or devices, and the moment anything else
goes wrong in the page.

Options, cheapest first:

1. **Take `command` out of the HTTP API.** Keep it in `config.toml` only, and show it read-only in
   Settings. `extra_args` still reaches `llama-server`, but choosing the binary is the direct
   route to arbitrary code, and it is the setting least likely to be changed from a phone.
2. **Give proxy mode a login.** Caddy can do it without touching Nektar (`basic_auth`, or
   `forward_auth` against Tailscale's identity). Document it in `docs/phone.md` as the default
   for a tailnet that isn't one person's.
3. **A per-install secret for local callers**, if other local users are ever in scope: a token in
   a `0600` file that the desktop app passes to its window, or a Unix socket for the app. This is
   the only option that separates local processes, and it costs the most.

### What was done

Option 1, taken further than written, because the command was not the only way in. The installed
`llama-server` has options that, as extra arguments, start programs or write where they are
told: `--video-ffmpeg-dir` (the folder it runs ffmpeg from), `--tools`, `--agent`,
`--mcp-servers-json` and `--mcp-servers-config` (its built-in tools and MCP servers), and
`--log-file`, `--log-prompts-dir` and `--slot-save-path`. So closing `command` alone would have
left the finding open.

What only the config file sets now (`crates/nektar-server/src/config_only.rs`):

- **the command.** `POST /llama/serve/settings` keeps the file's, and refuses a body that names
  another. Settings shows it read-only, with the file's path and key.
- **extra arguments that have the runner start programs**: any option with `mcp`, `tool`,
  `agent`, `ffmpeg`, `exec`, `cmd`, `command`, `script`, `plugin` or `hook` in one of its names.
- **extra arguments that name a file, a folder or an address**: by the option's name (`--path`,
  or ending in `-file`, `-dir`, `-path`, `-url`), by what `llama-server --help` calls its value
  (`FNAME`, `FILE`, `PATH`, `DIR`, `URL`), or by a value that reads as a path or a URL.

The rule is the same in all three places arguments are saved: the router's
(`/llama/serve/settings`), a model's (`/llama/models/options`) and `flm serve`'s
(`/flm/serve/settings`). One of these arguments that the file already has can stay while the
options around it change, or be taken away; it can't be added or changed. The refusal names the
file and the key. `POST /llama/serve/restart` and `/flm/serve/restart` read the file again, so
an edit there is applied from Settings, without quitting Nektar.

What stays Settings' to set, from any device, is what the user asked to keep: the numbers and
switches a model runs with, and the files of a model's configuration, which the runner reads and
doesn't run (`--lora`, `--lora-scaled`, `--control-vector`, `--grammar-file`,
`--json-schema-file`, `--chat-template-file`, `--lookup-cache-static`). On the installed
`llama-server`'s 268 options the rules sort 10 as starting programs, 14 as naming a place, and
13 as a model's files.

Tested in `config_only.rs` (7 tests of the sorting and of stay-or-go), in `tests/server.rs`
(`the_command_and_what_could_run_or_write_are_the_config_file_s_to_set`,
`flm_serve_s_arguments_that_name_a_place_are_the_config_file_s_too`, and three refusals in the
model options test) and in `e2e/llama-serve.spec.ts`.

Still open:

- **The list is by name.** A future `llama-server` option that runs something under a name the
  rules don't catch would pass. The rules err towards the file (an unknown option with a
  path-like value is the file's), but they are a deny-list over someone else's program.
- **Without `--help`.** For `flm`, whose options Nektar doesn't read, and for `llama-server` when
  its `--help` can't be run, an argument is judged by its name and value alone: a relative file
  name under an option the rules don't know passes.
- **What the page's authority still reaches.** Reading a local file as a model or an adapter,
  moving the models folder, pointing Nektar at another `llama-server` or remote API, and every
  chat. Options 2 and 3 above are what would narrow who has that authority; neither is done.

## 2. No Content-Security-Policy, and no framing rule

**Gain:** high. **Effort:** small.

The page renders model output and fetched web text as HTML through `{@html mdBlock(...)}`
(`Markdown.svelte` line 22, `Reasoning.svelte` line 43). The renderer is hand-written:
`markdown.ts` plus `math.js`, 323 dense lines carried over from another project, which builds
MathML with attributes. It is written carefully, but it is the only thing between a prompt
injection and script on the page's origin, and finding 1 says what that script could do. The
server sends no `Content-Security-Policy` on any page response (`page.rs` sets only
`Content-Type`, `Cache-Control` and the cookie).

Separately, nothing stops another site from putting Nektar's page in a frame and tricking clicks
onto it.

Recommended, in `page::serve` for HTML responses:

```
Content-Security-Policy: frame-ancestors 'none'; object-src 'none'; base-uri 'none'
X-Content-Type-Options: nosniff
Referrer-Policy: no-referrer
```

These three directives are free: nothing in the page needs framing, plugins or `<base>`.

The directive that would actually contain an escaping bug is `script-src 'self'`. `index.html`
has no inline script, so the page itself is ready for it. The obstacle is the reply preview: a
`srcdoc` frame inherits its parent's policy, so model-written pages with inline scripts would
stop running. To have both, load the preview frame from a document of its own (a static
`/preview-frame.html` with its own permissive policy, still `sandbox="allow-scripts"`, which
receives the HTML by `postMessage`) instead of `srcdoc`. That is a contained change to
`PreviewPanel.svelte` and one more file, and it should be tried in both Chromium and WebKitGTK
before it is relied on.

Also worth doing, whatever happens to the policy: unit tests for `mdBlock` and `texMath` with
hostile input (see [04](04-tests-and-coverage.md)). Today one browser test covers it.

## 3. The page-only check is written by hand in each handler

**Gain:** medium. **Effort:** small.

`/store` and `/turns` are protected by a router layer, `check_page` (`store_routes.rs` line 68).
Every other page-only route repeats the check as its first lines, about 30 times across
`routes.rs`, `llama.rs`, `models.rs` and `remote.rs`, in three strengths:

| Check | Used for |
|-------|----------|
| `is_from_page` | reads |
| `is_from_page && has_page_header` | `/llama/files`, `DELETE` of a download |
| `is_from_page && is_page_change` | changes with a JSON body |

All current routes were checked and each has a guard. The risk is the next route: a handler added
without the two lines is open to any local caller, and nothing fails. Separately, the outer
middleware `check_api_caller` covers only a list of path prefixes (`API_PATHS`, `guards.rs`
line 31), so a new top-level path is outside it by default.

Suggested shape:

```rust
let page_only = Router::new()
    .route("/flm/models", get(models::library))
    // ... every page route
    .route_layer(middleware::from_fn_with_state(app.clone(), require_page));
```

where `require_page` applies `is_from_page` to everything, the header to everything, and the JSON
content type to methods that carry a body. Handlers lose their `ConnectInfo` and `HeaderMap`
parameters where they only served the check. New routes are closed unless added to the open
router on purpose.

## 4. Reads that make the server act, without the page's header

**Gain:** low. **Effort:** none beyond finding 3.

`GET /web/search`, `GET /web/page`, `GET /llama/hf` and `GET /flm/models?refresh=1` need only
`is_from_page`. A plain `<img src="http://127.0.0.1:8790/web/search?q=...">` on any site sends no
`Origin` and the right `Host`, so it passes. The other site can't read the answer, and the
fetches go only to public addresses, but it can spend DuckDuckGo's patience (the five-minute
pause after a bot check, `web.rs` line 90) and so switch web search off for a while. Requiring
the header on every page route closes it.

Two routes can't send the header today because the page uses `EventSource` for them
(`api.ts` lines 370 and 387). `turns-api.ts` already reads its event stream with `fetch`; the two
download streams can do the same.

## 5. A starting server removes another instance's containers

**Kind:** bug. **Gain:** medium. **Effort:** small.

`Sandbox::clean_up` (`sandbox.rs` line 356) runs at every start (`lib.rs` line 550) and does
`podman rm --force` on every container labelled `nektar-sandbox`. The label is the same for every
instance. The project explicitly supports a debug build beside the installed app, with separate
data folders, so starting `cargo run -p nektar-server` while the installed app is running code
for a reply kills that run. The systemd service restarting has the same effect on a desktop app
on the same machine.

Fix: put the instance in the label, for example a hash of the data folder
(`--label nektar-sandbox=<hash>`), and filter on it. The integration tests never reach the real
Podman (`tests/server.rs` line 81), so running the test suite is safe today.

## 6. Smaller points

- **The session cookie has no `Secure` attribute** (`page.rs` line 96). It only matters when FLM
  needs an API key and the page is served through the proxy over HTTPS; add `Secure` when the
  request came under an allowed host.
- **`pasted_files` reads whatever file addresses are on the clipboard** (`src-tauri/src/files.rs`).
  That is the feature, but it is callable by script on the page at any time, not only during a
  paste. Low risk; noted for completeness.
- **`PR_SET_PDEATHSIG` follows the spawning thread**, as the comment in `supervisor.rs` line 164
  says. It is correct while `start` is called from a tokio worker. If a start ever moves into
  `spawn_blocking`, the runner would be killed when that thread is reaped. A debug assertion or a
  dedicated long-lived spawner thread would make the assumption hold by construction.
- **`/profile` and `/health` are open to any local caller** by design. They carry timings and
  token counts, not text, so nothing leaks, but it is worth remembering if the Monitor's records
  ever grow a prompt preview.
