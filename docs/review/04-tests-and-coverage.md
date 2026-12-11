# 4. Tests and coverage

**Gain:** medium. **Effort:** small.

**Status:** the first two gaps below are closed, and coverage has a command; see
[what was done](#what-was-done). The rest of this page describes the tests as they were reviewed.

## What exists, and what it did

| Suite | Size | Result here |
|-------|------|-------------|
| Unit tests in the server crate | 184 tests, about a fifth of the crate's 27,000 lines | all pass in 4 s |
| `crates/nektar-server/tests/server.rs` | 129 tests in one 6,665-line file | all pass in 15 s |
| The real-sandbox test, ignored by default | 1 | passes when asked for |
| Desktop shell (`src-tauri`) | 2 tests | pass |
| Browser tests, Chromium | 147 tests in 28 spec files | all pass in 59 s |
| Browser tests, WebKit project | same specs | not run |
| App tests in WebKitGTK (`e2e/app`) | 1 spec file, about 17 tests | not run: they open windows in a graphical session |

The tests are well built. Each integration and browser test starts its own server on a free port
with its own data folder, against stand-ins for FLM, llama.cpp, Hugging Face, an OpenAI API,
ComfyUI, NVML, DuckDuckGo and Podman. Nothing reaches the network, the real model runners, or
the installed app's data.

## Coverage

**Line coverage could not be measured.** The machine has no `cargo-llvm-cov` or `cargo-tarpaulin`.
The only `llvm-cov` present is ROCm's LLVM 22, and Fedora's `rustc` 1.100 uses LLVM 23, whose
profile format it can't read. Nothing was installed for this review. What follows is coverage by
structure: which routes, modules and behaviours have a test that names them.

### Covered well

- **Every route has integration tests.** Each route path in `routes.rs`, `store_routes.rs` and
  `turns/mod.rs` appears in `tests/server.rs`, from 1 mention (`/fork`, `/recognized`, `/preview`)
  to 43 (`/v1/chat/completions`).
- **The guards.** About 30 paths appear beside a 403 assertion: foreign origin, rebound host,
  missing page header, across `/store`, `/flm`, `/llama`, `/remote`, `/sandbox` and `/web`.
- **The store.** 22 unit tests cover migrations from each old schema version, the message tree,
  forks, drafts, and attachment lifetimes.
- **ComfyUI workflows** (18 tests), **llama.cpp model registration** (12), **FLM translation** (13).

### Gaps, most important first

1. **Nothing runs the tests automatically.** The repository has no CI configuration. Every check
   in `docs/development.md` depends on being remembered. A workflow that runs `cargo fmt --check`,
   `cargo clippy`, `cargo test`, `pnpm verify` and `pnpm e2e` on push would take a few minutes per
   run; all of them pass today, so it can be turned on as it is.

2. **The page's pure logic has no unit tests.** There is no unit test runner in `web/`; everything
   is tested through the browser. That is right for components, and wrong for these, which are
   plain functions with many edge cases:

   | File | Lines | What a bug costs | Tested by |
   |------|-------|------------------|-----------|
   | `markdown.ts` | 164 | XSS on the page's origin | one browser test with one hostile string (`user-markdown.spec.ts` line 98) |
   | `math.js` | 323 | the same: it writes MathML with attributes | indirectly |
   | `documents.ts` | 334 | wrong text sent to the model from a PDF or Word file | `attachments.spec.ts` |
   | `context.svelte.ts` | 140 | the meter disagrees with the server ([03](03-json-as-the-domain-model.md)) | `compaction.spec.ts` |
   | `import.ts`, `comfy-metadata.ts` | 271 | a conversation imported wrongly | `import.spec.ts` |

   Vitest fits: it reads the Vite configuration already there, so the modules' imports resolve as
   they do in the build, and it is one development dependency. Start with `mdBlock` and
   `texMath`: a table of hostile inputs
   (`<img onerror>`, `javascript:` links, quotes inside link targets, `\color{...}` and
   `\href`-like commands in formulas, unbalanced braces) asserting the output contains no tag or
   attribute the renderer didn't write.

3. **The turn loop's limits and failure paths.** Searching `tests/server.rs` finds no test for:
   - a model that keeps calling tools until `max_rounds` (`run.rs` line 477);
   - the fourth web search in one answer ("Search limit reached", line 527);
   - a call to a tool that doesn't exist (line 519);
   - a turn whose task panics (`failed_if_it_panics`, `turns/mod.rs` line 594).

   `turns/run.rs` has 1,990 lines of production code and 6 unit tests, and `turns/mod.rs` has 747
   and none; the integration tests carry them. The happy paths of every tool are covered
   (`use_skill` 17 mentions, `generate_image` 13, `read_skill_file` 8, the run tool 9), so these
   four are the remainder. The stand-in FLM can already be scripted to return tool calls, so each
   is a short test.

4. **The sandbox's isolation is asserted on strings.** The default suite checks the arguments
   passed to a fake Podman (`sandbox.rs` line 962). The one test that proves the network is off
   and the filesystem read-only is ignored unless asked for. That is the right default for a
   laptop without the image, but it should run wherever the image exists: on CI, or as a line in
   `docs/development.md`'s checklist. It takes 11 seconds.

5. **The two runners' supervision has little direct coverage.** `llama_serve.rs` (353 lines, 1
   test), `flm_serve.rs` (244, 1) and `pulls.rs` (648, 2) are exercised mainly through
   integration tests that start the stand-ins. A crashed runner, a runner that never answers on
   its port, and a restart while a start is in flight are worth a test each in `supervisor.rs`,
   which has the harness for it.

6. **`tests/server.rs` is one file.** At 6,665 lines it is the largest file in the repository.
   One binary is right for link time; split the source into modules under `tests/server/`
   (`store.rs`, `turns.rs`, `llama.rs`, `guards.rs`, ...) with the shared harness in `mod.rs`.

7. **The desktop shell.** `exports.rs` (saving a download through a dialog) has no unit test and
   depends on the app suite, which needs a graphical session and so is the suite most likely to
   be skipped.

## What was done

- **CI.** `.github/workflows/ci.yml` runs `cargo fmt --check`, `cargo clippy` with warnings as
  errors, `cargo test`, `pnpm verify`, the unit tests and the Chromium browser tests, on each
  push to `main` and each pull request. Every command in it passes here with `CI=1`; the
  workflow itself has not run, as it runs when it is pushed.
- **Unit tests for the page** (gap 2), with Vitest: 152 tests in four files beside what they
  test.
  - `markdown.test.ts` reads what `mdBlock` writes as a browser would (with parse5, which
    follows the HTML standard's parsing) and checks it holds only the elements and attributes
    the renderer writes: for 63 hostile texts, in prose, in each markdown construct and in
    formulas; for every prefix of each, as a reply is written; and for 3,000 texts put together
    from hostile pieces. None got through. Loosening `math.js`'s colour pattern makes six of
    them fail, so the tests do see such a hole.
  - `comfy-metadata.test.ts` builds PNG and WebP files a chunk at a time, and `import.test.ts`
    reads exported conversations with the store stood in for.
  - Line coverage of what they test: `markdown.ts`, `import.ts`, `comfy-metadata.ts` and
    `util.ts` 100%, `math.js` 81%.
- **Coverage.** `pnpm --dir web test:coverage` for the page's unit tests; the workflow measures
  the Rust tests with `cargo llvm-cov` when run by hand. `docs/development.md` has both.

Still open: `documents.ts` (it needs pdf.js, which wants a browser), the rest of `math.js`'s
commands, gaps 3 to 7, and line coverage of the Rust code, which was still not measured here:
this machine has no `llvm-cov` that reads rustc's profiles, and nothing was installed.

## Getting real numbers

```bash
sudo dnf install llvm
```

```bash
cargo install cargo-llvm-cov
```

```bash
cargo llvm-cov --workspace --html
```

The `llvm` package must be the version `rustc -vV` reports (23 today), which Fedora's own
package is. For the page, Playwright can collect
V8 coverage from Chromium during `pnpm e2e`, which would show what the browser tests leave
untouched in `web/src`.
