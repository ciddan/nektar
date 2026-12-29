# Maintainability review, 28 December 2026

What a review of Nektar's factoring, duplication and brittleness found, at `342589bf` on the
branch `memories`, with that day's uncommitted speech changes in the tree. It is not a security
review: a few pointers for one are [at the end](#for-the-security-review). The open actions of
the earlier review are in [README.md](README.md); [their status](#the-12-december-actions) is
below.

## How it was done, and how far to trust it

Four reviewers read the code in parallel, one chunk each. Nothing was compiled, run or tested:
every claim is from reading.

- **C** — the conversation core: `turns/`, `store/`, the routes and the chat pipeline, and the
  harness of `tests/server.rs`.
- **E** — runners and models, settings, the sandbox and packages, ComfyUI, RunPod, training, web
  search, speech, telemetry, the stand-ins and the Tauri shell. This reviewer handed manifests,
  web, speech and the stand-ins to three sub-reviewers.
- **P** — the page's stores, API clients and helpers, its unit tests and the browser tests.
- **U** — the page's components, views and stylesheets.

Each finding says whether it is **confirmed** (read on the lines cited) or **suspected** (follows
by reasoning, not verified). **Re-read** marks the ones whose central claim was checked a second
time when the reports were merged. Totals such as "about 25 copies" come from searches: the lines
cited were read, not every instance counted.

Severity: **high** will cause bugs or block change soon; **medium** is a real ongoing cost;
**low** is worth doing when nearby. Size: **S** under a day, **M** a few days, **L** more.

Paths are shortened: `src/` is `crates/nektar-server/src/`, `tests/` is
`crates/nektar-server/tests/`, `lib/`, `views/` and `styles/` are under `web/src/`, and `e2e/` is
`web/e2e/`. Anything else is from the repository's root. A file named without a line number in a
list, such as `turns/jobs.rs` or `markdown.ts`, is a bare module name: the server's are under
`src/`, the page's under `lib/`. Line numbers are as of the commit above and will drift.

## Summary

The foundations are sounder than the pace suggests: the store, the turn's control flow, the
RunPod watcher, `Supervisor`, and the page's HTTP path and write queue are well built. What is
eroding is the layer where features are added. Between 12 December (`8be8b9f7`) and this review
the server's source went from 31,412 to 93,527 lines in 244 commits, and most new features were
built by copying a neighbour, because a tool, a setting, a settings card, a step line and a dialog
have no shared shape.

- **Factoring**: mixed. The primitives are good; there is little between them and whole features.
- **Duplication**: little copy-paste (under 1% of lines, by a mechanical pass that ignores
  names), but much of the same idea written again per feature.
- **Brittleness**: the real problem. Data is typed where it is written and read back by string
  key, some behaviour depends on English wording, and tests are paced by the wall clock.

### Five structural problems, in order

1. **A setting costs about ten hand edits in two languages** — C6, C11, E2, E5, P2, U2. Nothing
   ties the server's keys, defaults and bounds to the page's copies, and a mistyped key is
   silently the default. It is also why dozens of limits a user can run into are still constants.
2. **Typed on write, string-keyed on read** — C2, C3, C7, E1, E14, P5. A renamed field compiles
   and passes its writer's tests, then silently breaks a reader.
3. **A tool has no common shape** — C1, C8. A new one is about ten edits in four or five files,
   two of which fail silently.
4. **No shared components between global CSS and whole features**, and the same one level up on
   the server — U2, U3, U4, U8, U9, U10; E6, E7, E8, E10, E11, E13.
5. **Tests wait on the clock, and the central logic has no unit tests** — C12, C13, E4, P6, P9,
   P11, P12.

### Fix first

Thirteen defects found on the way. Each is small, and each is described under the finding named.

All thirteen are fixed on the branch `review-fixes` (28 December), each with a test that fails
without the fix. The finding's section says what was done, and what of the finding still stands.

| # | What happens | Finding | Status |
|---|---|---|---|
| 1 | Escape with a menu open stops the streaming reply; five menus don't mark it handled | U1 | Fixed |
| 2 | A queued message is deleted on any failure to send it, including a transient database error | C5 | Fixed |
| 3 | Settings are written back whole from a copy loaded once, so a page left open reverts a limit changed on another device | P1 | Fixed |
| 4 | A page left open on a chat goes stale, and sending from it silently forks the chat | P3 | Fixed |
| 5 | The guard against a model repeating a spent tool matches English text that five tools don't use | C3 | Fixed |
| 6 | A new tool not added to a list of 21 names is counted as a web-search round | C1 | Fixed |
| 7 | One failed poll during a picture ends the wait without cancelling: the turn fails and ComfyUI keeps the GPU | E10 | Fixed |
| 8 | Starting a turn is several separate writes; a failure between them leaves a question with no reply | C4 | Fixed |
| 9 | A typo anywhere in the config file silently puts the RunPod watcher on default limits, with a pod live | E2 | Fixed |
| 10 | The FLM and Hugging Face downloads each check the other's slot only before an await, so two can start | E7 | Fixed |
| 11 | The bin's sweep deletes database rows first and folders after; a stop in between orphans them | E8 | Fixed |
| 12 | Saves of the config file aren't locked and share one temporary name, so two at once lose one | E2 | Fixed |
| 13 | SearXNG's HTTP status is never checked, so a 429 surfaces as a JSON parse error | E3 | Fixed |

### All findings

| # | Finding | Kind | Severity | Size |
|---|---|---|---|---|
| C1 | Tools have no common shape | Factoring | High | M–L |
| C2 | Steps and the reply body are typed on write, read by key | Brittleness | High | M |
| C3 | Loop control depends on the wording of tool results | Brittleness | Medium | S |
| C4 | Starting a turn is several separate writes | Brittleness | Medium | S |
| C5 | A queued message is deleted on any failure to send it | Brittleness | Medium | S |
| C6 | Page settings are read by key in about twelve places | Duplication | Medium | M |
| C7 | The request to the model is a raw value mutated by index | Brittleness | Medium | M–L |
| C8 | Three assemblies of "start a reply turn" | Duplication | Medium | S–M |
| C9 | Every step change re-sends the whole steps array | Brittleness | Medium | S–M |
| C10 | `/v1/responses` is a second, older path to the runner | Duplication | Medium | S–M |
| C11 | Hard-coded limits in the conversation core | Rule | Medium | S each |
| C12 | Integration tests wait by wall clock | Brittleness | Medium-low | S–M |
| C13 | `App` is the only seam, and layers reach across it | Factoring | Low-medium | M |
| C14 | The loop that follows a ComfyUI run exists twice | Duplication | Low-medium | S |
| C15 | Small repeats and positional row mapping in the store | Duplication | Low | S |
| E1 | External answers are read by key and degrade silently | Brittleness | High | M |
| E2 | Adding a setting takes about six edits, in four idioms | Factoring | High | M |
| E3 | Web search fails silently at the provider edge | Brittleness | High | S–M |
| E4 | The stand-ins accept nearly anything and exist in copies | Brittleness | Medium-high | S to L |
| E5 | Hard-coded limits in runners, sandbox and services | Rule | Medium | S each |
| E6 | The layer above `Supervisor` is written three times | Duplication | Medium | M |
| E7 | Two download mechanisms that exclude each other by asking | Duplication | Medium | S–M |
| E8 | Three per-conversation folder stores, and no orphan collection | Factoring | Medium | M |
| E9 | Guards copied and drifted | Duplication | Medium | S |
| E10 | HTTP plumbing is redone per module | Duplication | Medium | M |
| E11 | Running a child under a time and size limit, per module | Duplication | Medium | M |
| E12 | `sandbox.rs` and `web/mod.rs` are each several modules | Factoring | Medium | S each |
| E13 | A package ecosystem has no shared shape | Factoring | Medium | M |
| E14 | Errors are strings, and callers classify them by text | Brittleness | Low-medium | S each |
| E15 | Smaller points | Residue | Low | S each |
| P1 | Settings are written whole from a copy loaded once | Brittleness | High | S, S, M |
| P2 | Every limit lives in about six places across two languages | Duplication | High | M |
| P3 | A page left open on a chat goes stale and forks it | Brittleness | Medium | S |
| P4 | Three reconnection loops for event streams | Duplication | Medium | S–M |
| P5 | Hand-written wire types: none retired, more added | Brittleness | Medium | M |
| P6 | Browser tests pace "while it answers" by wall clock | Tests | Medium | S each |
| P7 | `convs.svelte.ts` does four jobs | Factoring | Medium | S–M |
| P8 | `chat`, `queue` and `jobs` coordinate by polling | Factoring | Medium | S–M |
| P9 | The stores that matter most have no unit tests | Tests | Medium | S each |
| P10 | About fifteen load stores re-implement one shape | Duplication | Medium-low | S |
| P11 | The browser-test harness copies its starter five times | Tests | Medium-low | S to L |
| P12 | Chat-thread specs are bound to class names and order | Tests | Medium-low | S–M |
| P13 | `api.ts` is still the catch-all | Factoring | Low-medium | S |
| P14 | Two thirds of the non-null assertions do nothing | Residue | Low | S |
| P15 | Small residue in the page's modules | Residue | Low | S |
| U1 | Escape is a convention every overlay re-implements | Brittleness | High | S–M |
| U2 | The settings limit field is hand-written about 25 times | Duplication | Medium | S–M |
| U3 | Turn steps: one line shape written about 14 times | Duplication | Medium | M |
| U4 | No shared dialog or confirm | Duplication | Medium | M |
| U5 | Newer features hold server calls and state in components | Factoring | Medium | M |
| U6 | Parents restyle children's internals through `:global` | Brittleness | Medium | M |
| U7 | Cross-component contracts held by DOM strings | Brittleness | Medium | S |
| U8 | Approval cards and notes are three parallel copies | Duplication | Medium | S–M |
| U9 | The three serve cards are drifted copies | Duplication | Medium | S–M |
| U10 | Inline rename is built four times | Duplication | Low | S |
| U11 | The active-row listbox is built three times | Duplication | Low | S |
| U12 | Variants of global controls are re-declared locally | Duplication | Low | S |
| U13 | A settings card is registered in three places | Residue | Low | S |
| U14 | Small helpers are repeated instead of living in `util.ts` | Duplication | Low | S |
| U15 | Residue in components | Residue | Low | S |

## C. The conversation core

### C1. Tools have no common shape

Factoring · high · M–L, one tool at a time, newest first · confirmed · re-read (the dispatch and
the list of names)

- `src/turns/tools/mod.rs`: the `Tools` struct holds every tool's state, about 30 fields.
  `definitions()` is at 512-569. `max_rounds()` at 572-600 sums per-tool constants (78-94).
  `call()` at 648-753 is a 20-arm match on `(name, coding, comfy)` that writes the same
  `tokio::select!` over the tool and `stopped(stop)`, with `stop_step`, six times. "There is no
  tool named" is written at 613, 629, 641, 749 and 864.
- `searching_tool()` at `src/turns/tools/mod.rs:995-1020` is a list of the 21 tools that are
  *not* web search's. A new tool left out of it is counted as a web-search round.
- Definitions have two homes. The older tools (run, clone, install, download, image, loras,
  nodes, web, map) have their names and JSON definitions in `src/turns/request.rs:728-1260`, a
  2,007-line file that also holds message shaping, the skills' system text and helpers such as
  `cut` and `size_text`. The newer ones (documents, proposals, view, training, memories) define
  theirs in their own files.
- Arguments: every tool parses `call.args` again into an untyped `Value`, in two variants over 17
  sites (`src/turns/tools/code.rs:262` and `src/turns/tools/web.rs:120` against
  `src/turns/tools/download.rs:94` and `src/turns/tools/map.rs:82`), though
  `src/turns/unread.rs:26-49` has parsed them once already. No tool has a `Deserialize` struct
  for its arguments. `args_of` and `text_arg` (`src/turns/tools/documents.rs:122-132`) are reused
  only by `memories.rs`.
- The block `step.state = State::Err; step.err = Some(why); format!("Error: {why}")` appears 19
  times, twice in `src/turns/tools/web.rs:149-154, 219-224` alone.
- Where Clippy's limit on arguments went: tool functions take six to eight parameters, with
  unrelated values bundled into tuples to stay under it (`src/turns/tools/view.rs:179-181`,
  `src/turns/tools/web.rs:114-116`, `src/turns/tools/documents.rs:275`,
  `src/turns/tools/training.rs:203`, `src/turns/run.rs:1539-1542`). There are about 23 such
  signatures and no `#[expect(clippy::too_many_arguments)]` in the chunk.

**Why it matters.** A new tool needs about ten coordinated edits in four or five files. Two of
them fail silently: `searching_tool` here and `FROM_OUTSIDE` in C2. The file went from 330 to
1,069 lines since 12 December.

**Change.** A `Tool` trait, or an enum of tool structs, with a name, a definition, its system
text, its rounds and `call(cx, args) -> Outcome`; arguments typed with serde; one wrapper for
stopping and for the step's bookkeeping. `src/turns/tools/memories.rs` already has this shape
(`Remembering::of`, `system`, `tools`, `rounds`, and `memory_call`).

**Fixed on `review-fixes`.** Only the defect: `searching_tool` names web search's two tools,
`search` and `open`, and no longer lists every other. `propose_document` was missing from the list,
so a round that proposed a document used up a search. A name no tool has is now refused, where with
web search on it was run as a search (`tests/server/tool_rounds.rs`). The finding itself stands.

**Fixed on `tool-shape`.** What the tools are to the model is held still first: every tool's
definition, the system text, the rounds and the answer to a call of a tool that isn't offered, over
288 mixes of settings, skills and models (`tests/server/tools_offered.txt`), and what each tool
makes of arguments of the wrong kind (`tests/server/odd_arguments.txt`). The block that fails a step
and tells the model why is `failed` (`src/turns/tools/outcome.rs`), and the race between a tool and
the user's stop is `until_stopped` (`src/turns/answer.rs`), with the step it was at marked in one
place too (`answer` in `src/turns/tools/family.rs`). "There is no tool named" is written once.

Then the shape: `Family` (`src/turns/tools/family.rs`) is the tools that share what they keep through
an answer, with their names, definitions, system text, rounds, whether each is offered, what a stop
does to a call of it, and the call. The ten families are listed once, in `src/turns/tools/mod.rs`,
and the request's tools, the rounds, the system text and the dispatch all go through that list. What
a new tool leaves out doesn't compile: a new tool is a file and its line. The definitions stand with
their tools, `searching_tool` and the bundled tuples are gone, and `request.rs` went from about 2,000
lines to 1,233. What several families use is `Shared`.

Last the arguments: a call's are parsed once, where it is found out whether they can be read
(`src/turns/unread.rs`), and each tool reads them into a struct of its own. The structs' fields have
readers named for what they take (`src/turns/tools/args.rs`), and a field given as another type is
as if it were left out, so no call is refused that wasn't. Where two tools differed in what they
take, a number written as text among them, they still do. Nothing of the finding is left standing.

### C2. Steps and the reply body are typed on write, read back by string key

Brittleness · high · M, one kind at a time · confirmed · re-read (the derive, `FROM_OUTSIDE`, the
`LIKE`) · extends T1

- The write side is typed: `src/turns/steps.rs:12-14`. `Step` has 16 variants and derives
  `Serialize` only; the file's header says a step read back is read as JSON.
- Readers by key:
  - `src/turns/replay.rs:276-307` dispatches on `s["kind"]`, with about 41 keyed reads
    (`s["timedOut"]`, `s["exit"]`); line 358 matches the old error text `"not a text page ("`.
  - `src/turns/tools/mod.rs:961`: `stop_step` tests `s["state"] == "run"`.
  - `tell_settled` in `src/turns/run.rs` tests `s["kind"] == "proposal"`.
  - `src/store/conversations.rs:143-169` (`step_pictures_of`); 223-241 (`FROM_OUTSIDE`, six kind
    names that gate the approval of a memory through `is_from_outside`); 646-679
    (`fail_background_pictures` finds its rows with `body LIKE '%"background":true%'`).
  - Also `turns/going_on.rs`, `turns/jobs.rs`, `store/files.rs`, `store/documents.rs`,
    `store/conversation_export.rs` and `apps.rs`.
- Other untyped fields. `finish` is a bare string with nine values, written and matched in
  `src/turns/run.rs:186, 239, 1268-1282`, `src/turns/queue.rs:164-170`, `src/turns/steer.rs:121`,
  `src/turns/mod.rs:979, 1039` and `store/schema.rs`. `Queued.settings` is a `Value` read as
  `["model"]` and `["web"]` (`src/store/queue.rs:53, 92-93`), though `TurnSettings` exists.

**Why it matters.** Renaming a field or a serde attribute compiles and passes the writer's tests,
then silently breaks the replay of earlier answers, the clean-up at start or the gate on
memories. The store has to know the tools' kinds by name.

**Change.** Derive `Deserialize` on the step structs, with `#[serde(default)]` and an unknown
variant so that older replies still load, and read through the types. An `enum Finish`. Make
"from outside" and "pictures of" methods of `Step`.

**Fixed on `typed-reads`.** `Step` derives `Deserialize`, and every reader above goes through
`Step::read` or `steps_of` (`src/turns/steps/read.rs`): a missing or damaged field is its default,
and a kind Nektar doesn't know is `Step::Unknown`, kept as it is. A stored step is changed by
`Step::change`, which writes only the fields that differ. `Step::is_from_outside` and
`Step::pictures_kept` are exhaustive over the kinds, so the store names none. `Finish`
(`src/turns/finish.rs`) is an enum, a runner's own word its last variant, and the store's queries
take their words from it. `Queued.settings` is `TurnSettings`. What the model is told of a reply
with a step of every kind, those of older versions among them, is pinned by a file the readers by
key wrote (`src/turns/steps/replayed.txt`). Still standing: `Message.body` is a map, whose
`sources`, `files`, `skills` and `stats` are read by key; and rows with pictures made in the
background are still found by a part of their JSON, which now has one name and a test.
`store/documents.rs`, `store/conversation_export.rs` and `apps.rs` turned out to read no steps.

### C3. Loop control depends on the English wording of tool results

Brittleness · medium · S, and it falls out of C1 · confirmed · re-read

- `src/turns/last_round.rs:35-41`: `past_limit` looks for the text `" limit reached for this
  answer"` after one word. `src/turns/run.rs:1199` uses it to count idle calls, which end a model
  that keeps calling a spent tool (the reviewer also cites 1206 and 1029).
- Tools whose wording matches: `src/turns/tools/code.rs:259`, `src/turns/tools/mod.rs:790, 887`,
  `src/turns/tools/repo.rs:49`, `src/turns/tools/download.rs:203-206`,
  `src/turns/tools/install.rs:97`.
- Tools whose wording does not ("At most N … an answer"): `src/turns/tools/documents.rs:140`,
  `src/turns/tools/image.rs:83`, `src/turns/tools/proposals.rs:238`,
  `src/turns/tools/memories.rs:252, 451`, `src/turns/tools/view.rs:261, 303`.
- `last_round::set` adds and takes back its notice on a result's text by its suffix.

**Why it matters.** The guard doesn't cover five tools, and an edit to a message can switch it
off for the rest.

**Change.** A tool answers a typed outcome: its text, and whether the call was past its limit.

**Fixed on `review-fixes`.** A tool that refuses a call for its limit says so on the reply
(`Reply::past_limit`, `src/turns/reply.rs`), in each of the twelve places one does, and the loop
counts by that (`src/turns/run.rs`). `past_limit` and its wording are gone from `last_round.rs`
(`tests/server/tool_rounds.rs`). Still standing: `last_round::set` adds and takes back its notice
by the text's suffix, and a tool answers a string, not a typed outcome (C1).

**Partly done on `typed-reads`.** The request knows that its round is the last, and the notice is
only put after the latest result as the request is written out (`src/turns/sent.rs`), so nothing
takes it back by its suffix any more. Still standing: a tool answers a string (C1).

**Fixed on `tool-shape`.** Every tool answers an `Outcome` (`src/turns/tools/outcome.rs`): what the
model is told, and whether the call was past its tool's limit. The loop reads it there, and
`Reply::past_limit` and its flag are gone. Nothing of this finding stands.

### C4. Starting a turn in the store is several separate writes

Brittleness · medium · S · the mechanism confirmed and re-read; how often it bites is suspected

- `src/store/conversations.rs:358-404` (`start_turn`) upserts the conversation on one connection,
  calls `save_message` for the question and again for the reply, each in a transaction of its
  own, runs a separate `UPDATE … leaf_id`, then reads the conversation back. `start_again`
  (469-487) and `start_continue` (491-512) do the same.
- The caller `stored_for` (`src/turns/mod.rs:715-724`) saves first and reads the settings and
  skills (`stored_from`) second. On an error the handler forgets the turn
  (`src/turns/mod.rs:568-573`), but the empty reply with `"finish":"running"` stays saved until
  the next start marks it incomplete. `src/turns/queue.rs:108-129` has the same order.

**Why it matters.** A failure between the steps, such as a database busy past its five seconds,
leaves a question without a reply, or a "running" reply that nobody writes.

**Change.** One immediate transaction, with the `write_message(tx, …)` that exists; read what the
turn needs before committing.

**Fixed on `review-fixes`.** `start_turn`, `start_again` and `start_continue` each run in one
immediate transaction (`src/store/conversations.rs`, `tests/server/turn_start.rs`). Still standing:
`stored_for` in `src/turns/mod.rs` saves and then calls `stored_from`; if that fails, a reply stays
saved as being written.

**Finished on `long-tail`** (`28eb457a`). What a turn is written with is read before it saves
anything (`stored_for`, `src/turns/begin.rs`), so a read that fails leaves neither a question nor an
empty reply behind, whether the turn is a page's, a queued message's or a note's.

### C5. A queued message is deleted on any failure to send it

Brittleness · medium · S · confirmed · re-read

- `src/turns/queue.rs:66-98`: any `Err` from `send` leads to `remove_queued`, with only a
  `tracing::warn!`. `send` loses the store error's variant with `map_err(|e| e.to_string())` at
  line 129.

**Why it matters.** The comment means "its settings or its conversation gone wrong", but a
passing `Error::Internal` (SQLite busy, the disk) deletes text the user typed.

**Change.** Keep the store's `Error`. Drop the message on `Invalid` and `Missing`; hold it on
`Internal`.

**Fixed on `review-fixes`.** `start_next` drops a message only on `Invalid` and `Missing`. On
`Internal` or `Conflict` it keeps the message, holds its queue for the user to resume, and tries no
other while the store fails (`src/turns/queue.rs`, `tests/server/queue_kept.rs`).

### C6. Page settings are read by string key in about twelve places, each with its own clamp

Duplication · medium · M, by group · confirmed · T4, grown from 3 keys to about 40

- The readers: `src/turns/tools/code.rs:87` (11 keys), `src/turns/tools/download.rs:47`,
  `src/turns/tools/web.rs:32`, `src/turns/tools/image.rs:38`,
  `src/turns/tools/image_search.rs:77`, `src/store/documents.rs:131`,
  `src/store/memories.rs:137`, `src/store/bin.rs:22`, `src/app_pictures.rs:40`,
  `src/reasoning.rs:91-92`, `src/page.rs:91`, `src/turns/mod.rs:768-797`.
- Each writes "get a u64, clamp it to MIN..MAX, else DEFAULT" again, with three free constants a
  limit and its own closures. `Bounded` (`src/serve_settings.rs:1083`) is used only for the
  config file.
- The page copies every default and bound by hand (`lib/settings.svelte.ts:236-340`), and
  `Store::save_settings` accepts any map.

**Why it matters.** Each limit's default and bounds exist in two languages, and a typo in a key
is silently the default.

**Change.** One typed `PageSettings`, or a table of key, default, least and most, read once a
turn and written out for the page with ts-rs. E2, P2 and U2 are the same problem seen from the
config file, the page's store and the page's cards.

**Fixed on `settings-table`.** Every limit of the page's settings is one line of one table
(`src/page_limits.rs`; the macro is `src/page_limits/table.rs`): its key, type, default, least and
most. The table writes the structs the server reads, each value clamped as before, and `LIMITS` and
`LimitKey` in `server-types.ts`; a test fails when the page's file isn't what the table gives. The
answer's limits are read once a turn (`AnswerLimits`). Still standing: settings that aren't limits
(the theme, the model, the switches, the lists) are read by key where they are used, and
`Store::save_settings` accepts any map.

### C7. The request to the model is a raw `Value` that five modules mutate by index

Brittleness · medium · M–L for the core; accessor methods first are S · confirmed

- `Request { body: Value, start, from, … }` in `src/turns/run.rs`.
- `src/turns/room.rs` has 26 `["messages"]` accesses; `Clearable.at`
  (`src/turns/room.rs:298-305`) keeps indices relative to `request.start`.
- `src/turns/run.rs:1203` computes `push_message(body, answer) - request.start`;
  `src/turns/steer.rs:222-232` computes `at - request.start`.
- A tool result's text is edited in place for the context level (`src/turns/room.rs:223-229`),
  shortened (`src/turns/room.rs:124-162`), and given the last round's suffix (`last_round.rs`).
  `progress.rs` and `circles.rs` edit the array too.

**Why it matters.** The positions hold only by convention. An insert, or a merge of neighbours,
shifts them, and what shows is the wrong result cleared or a broken prompt cache, not an error.

**Change.** A type that owns the messages from before the turn and the turn's own rounds (the
call, its results, pictures shown), written out when it is sent. `own_mut()` and
`last_tool_result_mut()` can come first.

**Fixed on `typed-reads`.** `Sent` (`src/turns/sent.rs`) keeps the branch's messages and the
turn's own apart, and is written out when it is sent. `start` is gone from `Request` and from
every function that took it: a place among the turn's own is its place in that list, and a summary
of the branch replaces the other. What a turn sends, of seven turns that make room, take up a
message, go in circles and have their last round, is pinned to the byte in
`tests/server/whole_requests.txt`, written before the change. Still standing: each message is a
raw `Value`, whose text is edited in place for the context's level and when it is shortened, and
the asks for a note (`progress.rs`) and for suggestions (`suggest.rs`) are made of the written
request.

### C8. Three assemblies of "start a reply turn", and four structs that pass the same settings on

Duplication · medium · S–M · confirmed

- `src/turns/mod.rs:552-619`, `src/turns/queue.rs:77-133` and `src/turns/notes.rs:62-125` each do
  `turns.begin`, then `stored_for` or `stored_from`, `reply_setup`, a spawn of `run::run` and a
  spawn of `watch_turn`, with their own clean-up on failure.
- `Stored` (19 fields), then `Setup` (16), then `Asked` (14), then `Tools::new` pass
  `image_runs`, `web_rounds`, `image_search` and the code limits along one by one.
- `turns/mod.rs` (1,262 lines) holds the registry, the routes, this assembly and the event
  stream.

**Why it matters.** A new setting of a turn means four structs and three call sites.

**Change.** One `start_reply_turn(…)`, and one struct of limits passed whole.

**Fixed on `tool-shape`.** `start_reply` (`src/turns/begin.rs`) starts every turn that writes a
reply: the page's, the queue's and the notes' each say what is saved, and it saves that, starts the
turn and has it watched, or frees the runner when that fails. What each does besides when it fails
is meant, and still its own: the page is told why, a queued message is dropped or held, and a note
is tried later or let go. A turn that only writes a summary has a start of its own (`start_summary`),
as it writes no reply. `AnswerLimits` is handed on whole, safe search in it, so a new limit is a
line in `page_limits.rs` and where it is used. What a turn is written from moved to `begin.rs` with
it, which leaves `turns/mod.rs` 930 lines, the registry, the routes and the event stream among
them. Still standing: `Stored`, `Setup` and `Asked` hand on one by one what isn't a limit, as the
branch, the skills and the reasoning level.

### C9. Every step change re-sends the whole steps array, and the turn's event log is never trimmed

Brittleness · medium · S–M · the mechanism confirmed and re-read; the cost is suspected, not
measured

- `src/turns/reply.rs:157-169`: `add_step` and `set_step` clone the array and rebuild it, and
  `set()` (`src/turns/reply.rs:135-144`) clones it again and emits it whole.
- `emit` (`src/turns/mod.rs:198-205`) pushes each event's JSON onto `log.events: Vec<String>`,
  kept for the turn's life and `KEPT_FOR` after.
- A picture's progress calls this once a sampler step (`src/turns/tools/image.rs:317, 342`).
- `set_step` indexes `steps[at]` and would panic past the end, while `src/turns/steer.rs:128`
  sets the steps back to `[]` on the reply that goes on.

**Why it matters.** Settings allow up to 1,000 runs of 40,000 characters each. The memory held
and the bytes sent grow with the square of the number of steps.

**Change.** Emit `TurnEvent::Step { at, step }`, as jobs do (`src/turns/jobs.rs:157`), and hold
the steps typed in `Reply`.

**Done on `long-tail`** (`8152d892`). A step's change goes out alone (`TurnEvent::Step`, as a job's
did), and the page puts it in its place; a newer step of a background picture is told by itself too.
A step that isn't there is an error in the log and no longer a panic. Two things differ from the
proposal. The steps stay JSON in the reply, as a kept step may have fields this Nektar doesn't know.
And the log isn't trimmed: it grows with the number of changes now, not with the square of the
steps.

### C10. `/v1/responses` is a second, older path to the runner beside `chat::Call`

Duplication · medium · S–M · the structure confirmed; what a user sees of it is suspected

- `src/responses.rs:86-132` does its own admission, `runner_for`, filling of sampling, `prepare`
  and `upstream.send`.
- What `src/chat.rs:324-485` adds that this path lacks: `translate` into the runner's field
  names; reasoning levels; the remote API's retry without a refused field (437-483); the
  Monitor's record (`Turn::begin`, `record_turn`); the span of the model's call; the events of
  loading and waiting.
- Drift: the header at `src/responses.rs:1-11` still says "over FLM's chat completions", and
  `to_chat` writes `max_tokens` for every runner (`src/responses.rs:342-349`).

**Why it matters.** Whatever is added to chat is missing for a client of the Responses API.

**Change.** Translate with `to_chat`, send through `chat::ask` (it already serves the turn loop),
and translate its stream back.

**Done on `long-tail`** (`81c41e41`). `/v1/responses` asks through `chat::forwarded`
(`src/chat.rs`), the way of any other chat request, and translates what comes back. Its replies are
on the Monitor, in the profile and in the traces; a remote API that refuses a field is asked again
without it, and the field is left out from then on; llama.cpp's cache is told of the request. The
header is put right. The limit on the answer still goes to a remote API as `max_tokens`: a model
that takes only `max_completion_tokens` answered 400 before, and answers without the limit now.

### C11. Hard-coded limits a user can run into

The settings rule · medium · S each · confirmed as constants; "can run into" is judged from the
messages they produce

| Constant | Value | Where |
|---|---|---|
| `IMAGE_LIMIT` | 10 minutes a workflow run, also for other apps' runs | `src/turns/tools/image.rs:34`, `src/apps.rs:561` |
| `MAPS`, `MOST_PLACES` | 3, 10 | `src/turns/tools/map.rs:24, 27` |
| `CLONES` | 3 | `src/turns/tools/repo.rs:20` |
| `INSTALLS` | 3 | `src/turns/tools/install.rs:25` |
| `IN_FLIGHT` | 4 | `src/turns/jobs.rs:44` |
| `WEB_RESULTS`, `PAGE_CHARS`, `TEXT_CHARS` | 6, 4,000, 12,000 | `src/turns/tools/web.rs:46-53` |
| `SKILL_FILES`, `SKILL_FILE_DESCRIPTION` | 10, 4,000 | `src/store/skills.rs:49, 63` |
| `MAX_PICTURE`, `MAX_FILE` | 16 MB, 100 MB | `src/store_routes.rs:35-37` |
| the round budgets | 2 to 10 | `src/turns/tools/mod.rs:78-94` |
| `MOST`, notes a turn | 6 | `src/turns/progress.rs:28` |

`DocumentLimits::MOST_FILE_MB` (`src/store/documents.rs:125-126`) is tied to `MAX_FILE` only by a
comment.

**Why it matters.** The limits beside them (code runs, downloads, web rounds, image runs,
documents, memories) are settings already, so these are inconsistent as well as against the rule.

**Change.** Into C6's table. The most pressing: `IMAGE_LIMIT`, which cuts slow workflows short,
then `CLONES`, `INSTALLS`, `MAPS`, `IN_FLIGHT`, `PAGE_CHARS` and `TEXT_CHARS`.

**Partly done on `settings-table`.** `IMAGE_LIMIT`, `MAPS`, `MOST_PLACES`, `CLONES`, `INSTALLS`,
`IN_FLIGHT`, `WEB_RESULTS`, `PAGE_CHARS` and `TEXT_CHARS` are settings, each with its old value as
the default, a field on its feature's card and a line in its document. `MAX_FILE` and the
documents' own limit are one constant. Still constants: the skills' files and descriptions,
`MAX_PICTURE` and `MAX_FILE`, the round budgets, and the notes a turn.

**Partly done on `tool-shape`.** The round budgets are settings (`RoundLimits`), each at its old value:
the fewest rounds and those a steering message adds on the Model card, those for LoRAs and ComfyUI's
nodes on the ComfyUI card, those for training on the RunPod card. The 3 rounds kept for loading skills
are still a constant, as the fewest rounds covers them. Still constants besides: the skills' files and
descriptions, `MAX_PICTURE` and `MAX_FILE`, and the notes a turn.

### C12. Integration tests wait by wall clock in a dozen hand-rolled ways

Brittleness · medium-low · S–M, piecemeal · the pattern confirmed; flakiness suspected

- `tests/server.rs` and `tests/server/*.rs` have 74 `sleep(` calls and 52 hand-written
  `for _ in 0..N { …; sleep }` loops, with N from 2 to 500.
- Polling helpers with different budgets, in `tests/server.rs`: `recorded_turns` at 506 (one
  second in all), `rental_when` 10618, `training_when` 11024, `finished_reply` 11992, `all_quiet`
  12214 (and 100 ms to settle), `once_saved` 13016, `messages_when` 17315.
- Fixed sleeps that stand for "by now" or "nothing more happened", in `tests/server.rs`: 3483
  (700 ms, then expects a 409); 3734 and 5076 (300 ms, then asserts it stopped); 10650
  (`a_few_looks`); 12655 and 12697; 19874-19889 (speech's pacing asserted as counts of pieces in
  windows of time); 20283-20331.
- The harness runs `cargo build` from inside the tests to make the stand-in programs
  (`tests/server.rs:246-300, 19687`).

**Why it matters.** These pass or fail with the machine's load.

**Change.** One `eventually(what, probe)` with a single generous deadline, and counters or gates
in the stand-ins for the checks that nothing happened. The good pattern is there at
`tests/server.rs:12651` (`gated.asked_for(2).await`).

**Partly done on `tests-off-the-clock`.** `tests/server/waiting.rs` has the ways to wait:
`eventually`, with one deadline of two minutes, and a failure that says what was waited for;
`never_within` and `comes_to_rest` for the checks that nothing happens. The helpers with budgets of
their own and the hand-written loops are on it. FLM's stand-in holds a reply, Kokoro's its audio
and a removal its end until the test lets go, and "a few looks" are requests RunPod's stand-in
counted. A port given out is held until the tests end (`fake_flm::held_port`), those the server
picks among them. The test of speech's pacing holds both sides without a sleep: no piece is asked
for more than 2 s ahead of the listener, and none after the audio before it has run out.

As the first agent measured it: run by itself, the suite passed 5 times of 5 on `main` and 8 of 10
on the branch; with 4 copies at once, 1 of 20 and 34 of 40. That was before the last commits of the
branch, and it wasn't run under load after them. The failures on the branch, all of them:

- A chat that asked for a training while the watcher looked could be told of the pod twice: 2 of
  the 10 runs, and 2 of the 40. A race in the server, fixed since ("Found while fixing").
- The one test that starts a whole Nektar (`the_servers_nektar_started_stop_when_it_is_killed`)
  failed in 3 of the 40. The likely cause, read in the code and not seen, is another race in the
  server, which stands: a port it picks is free only until something else takes it. It is written
  down in the same place.
- The test of a stopped picture failed in 1 of the 40, for a wait it lacked and has now.

Two checks allow more than they did, as a request may be on its way when the test looks: after the
listener hangs up, Kokoro may be asked for one more piece (`kokoro_keeps_just_ahead_of_the_listener`
and `hanging_up_a_reply_s_audio_stops_its_making`), and once a pod is over, RunPod may be asked
more before it is left alone (`a_pod_is_rented_when_approved_and_ends_when_told`).

Still standing: the race for a port; the waits for which there is no sign, each a fixed time in which
something isn't to happen, so that a slow machine can miss a failure and not cause one (flm serve
and llama-server aren't started, RunPod is asked nothing where nothing is rented, a turn's parts
aren't counted, no page more is asked for, no more is made of a stopped reply, and the hang-ups and
the pod above); and the `cargo build`s in the harness: Cargo gives a test the paths of its own
package's programs only, and at a path guessed instead there may be one built earlier, which would
be tested unnoticed.

**Followed up on `long-tail`.** A server whose port is taken before it starts tries one other
(`d6924f38`, E6), which leaves the moment between finding a port free and the server binding it. The
waits in the unit tests of the download cache and of Kokoro have the two minutes of `eventually`
(`d96552dc`), and a stand-in for Kokoro ends with its test also when that fails (`1b70f569`).

### C13. `App` is the only seam, and layers reach across it

Factoring · low-medium · M, piecemeal · confirmed

- `src/lib.rs:442-503`: about 35 flat fields mix the runners' handles, the chat's state (`turns`,
  `jobs`, `arrived`) and each feature's cache (`geocoded`, `disk_use`, `app_pictures`,
  `scratch`). Everything in `turns/` takes `&Arc<App>`.
- `turns::model_facts` (`src/turns/mod.rs:1136-1153`) learns a model's context and whether it
  sees pictures by calling the `/v1/models` route's builder, `routes::listed_models`, and reading
  `m["id"]`, `m["input_modalities"]` and `m["context_length"]` from its JSON, at each turn's
  start and each `GET /turns/context`. Whether that is cached was not verified.
- `src/apps.rs:55` imports from `turns::tools::image`.
- `start_at_launch` (`src/lib.rs:812-831`) spawns six tasks that nobody watches.

**Why it matters.** Nothing in the turn's code can be built without the whole server, which is
why `turns/mod.rs`, `queue.rs`, `reply.rs`, `steer.rs`, `jobs.rs`, `answer.rs`, `summary.rs` and
`tools/mod.rs` have no unit tests (X7).

**Change.** Group the fields into four or five structs. A typed `ModelFacts` shared by the routes
and the turns (T2).

**Partly done on `long-tail`** (`6513b19b`). A workflow is filled in `src/workflow_fill.rs`, for the
model and for another app, which was written twice, so `apps.rs` no longer imports from
`turns::tools`. `ModelFacts` (`src/model_facts.rs`) is a type. What starts at launch goes through
`src/launch.rs`, which logs a panic, and does what is swept now and then the next time all the same.
Still standing: `App`'s fields are as they were; and `ModelFacts` reads the JSON of the list of
models, in one function, as the list passes on what the runners say.

### C14. The loop that follows a ComfyUI run exists twice

Duplication · low-medium · S · confirmed

- `src/apps.rs:548-650` (`follow`) and `src/turns/tools/image.rs:280-358` (`follow_comfy`) run
  the same `select!` over the wait, the states, the progress and stop-then-cancel, down to the
  same comment (`src/apps.rs:573`, `src/turns/tools/image.rs:306`). `image.rs` already abstracts
  where the result goes with `Sink` (`src/turns/tools/image.rs:249-276`).

**Why it matters.** A fix to one won't reach the other.

**Change.** A third sink, or a callback, for an app's runs.

**Done on `long-tail`** (`458c758d`). `src/comfy/run.rs` puts the queue's word and the websocket's
together, and gives a run's news one after another; a chat's reply, a job in the background and an
app's run each show them. It is neither a third sink nor a callback, so that each caller keeps its
own way to stop.

### C15. Small repeats and positional row mapping in the store

Duplication · low · S, piecemeal · confirmed

- The check of a list of files is written twice: `src/store/documents.rs:770-793` and
  `src/store/skills.rs:255-278`.
- Reading a settings key and upserting one are each written three times in
  `src/store/mod.rs:236-291`.
- The conversation's `SELECT` list is written three times (`src/store/conversations.rs:249, 276,
  951`).
- 261 `row.get(n)` calls by position, with the column lists kept apart from their mappers. In
  `src/store/queue.rs:103-124` the order of `COLUMNS` and the indices 5, 6, 7 and 8 must agree by
  hand.
- Each method of the store opens its own connection (`connect()` 21 times in
  `conversations.rs`), which is what makes C4 easy to write.

**Change.** `kv_get` and `kv_set`, one shared check of a file list, and mappers beside their
column lists.

**Done on `long-tail`** where it was a repeat (`0a1cc25e`). A setting is read and kept by `kept` and
`keep` (`src/store/mod.rs`), the files a skill or a document carries are checked in
`src/store/carried.rs`, a conversation's columns are listed once (with `28eb457a`), and a queued
message is read by its columns' names. The store's writers wait in line, and what only reads can't
write ("Found while fixing"). Left: the other reads by position, whose lists stand beside their
mappers.

### Splitting `tests/server.rs` (X6): where it would come apart

Not a finding: the file's size is known, and splitting it waits for the owner's word. Its section
markers give the seams: health and models, the chat proxy, sharing the GPU with ComfyUI, web
search, the Responses API, the Models section, `flm serve`, llama.cpp, the page's storage, the
unmarked block of sandbox, clone, download, install and map (about 6322-10150), the remote API,
RunPod, trainings, turns, the queue, steering, room between rounds, routes for other apps,
sampling, the bin, telemetry and speech.

What has to come out first:

- the harness at `tests/server.rs:58-515` (`Nektar`, `Options`, `nektar_with`, the builders of
  the stand-in programs, the hand-rolled HTTP client, `sse_events`, `recorded_turns`);
- the turn helpers from about 11933 (`turn_request`, `question`, `turn_events`, `saved_message`,
  `finished_reply`), which later sections lean on;
- the 17 `nektar_*` constructors;
- the polling helpers, as one `eventually`.

The six modules under `tests/server/` all begin `use super::*`, so they moved no dependencies.
`#[path]` modules of one test binary, as they are, is the right mechanism.

**Done on `tests-off-the-clock`**, on the owner's word of 29 December. `tests/server.rs` is the
root and no more, 227 lines: 47 files under `tests/server/` hold its tests by subject, and 12 more
hold what several of them share, the harness, the HTTP client, the stand-ins and the helpers for
turns. It was a pure move, checked twice over by script: the same 423 tests, with the same bodies,
and only visibility, imports, headers, eleven signatures the formatter wrapped again and one
relative path changed. No file is over 950 lines. The five tests of telemetry run themselves again
by name in a process of their own, so they ask by `telemetry::` and their name now, as the one in
`starts.rs` did.

## E. Runners, the sandbox and outside services

### E1. External answers are read by key, and an unknown shape degrades silently

Brittleness · high · M, piecemeal · confirmed by reading · re-read (the router's states, the GPU
check). It bites when the other program changes its answer, not before.

- llama.cpp's router. `load_state` (`src/runner.rs:875-884`) maps any `status.value` it doesn't
  know to `Unloaded`. `load_now` (`src/runner.rs:637-673`) then polls until `LOAD_TIMEOUT`, 600
  seconds (`src/runner.rs:46`), holding the `active` lock taken at line 258. A renamed state
  would make each chat with a local model wait ten minutes and fail, with the others queued
  behind it.
- More reads of that list by key: `src/runner.rs:215-218, 305-309, 496-502`, and the slots by
  `n_prompt_tokens` at 845-860.
- ComfyUI. `place` reads `queue["queue_running"]` and `job[1] == id`
  (`src/comfy/client.rs:294-316`); results come from `job["status"]["status_str"]` and
  `m[0] == "execution_error"` (`src/comfy/client.rs:360-366, 511-517`).
- Handing the GPU over. `comfy_busy` answers false when the answer doesn't parse
  (`src/gpu.rs:44-50`), so a changed shape reads as "ComfyUI has nothing on the GPU".
- AI Toolkit's config is reached as `config["config"]["process"][0]…` in three files:
  `src/training/files.rs:72`, `src/training/config.rs:196, 207, 452, 465`,
  `src/training/comfy.rs:330, 334`.
- The typed pattern is already there: `src/runpod/client.rs:73-214` and
  `src/runpod/toolkit.rs:50-148`.

**Change.** Serde structs at each boundary, with an explicit `Unknown` that is an error and not a
default. The router's list of models first (S), then ComfyUI's queue and history (S–M), then a
small accessor for the training config (S).

**Fixed on `typed-reads`.** Each boundary has its types beside the code that asks:
`src/runner/router.rs` for the router's list and slots, `src/comfy/answers.rs` for ComfyUI's queue,
history and memory, which the GPU check reads too, and `src/training/parts.rs` for AI Toolkit's
config. A part Nektar doesn't know is left out and said in the log, once (`src/answers.rs`). It
isn't an error by itself: a new word on the way to a loaded model, or a queue in another shape
beside a history Nektar can read, works today and still does. The word is named in the error that
follows. So a router that renames `loaded` can still keep a chat waiting for the ten minutes, but
the error then says why; and a queue Nektar can't read before a chat takes the GPU still lets the
chat go on, with a line in the log. By key still: `/object_info`, a refused prompt's reasons, the
websocket's progress, and LoraManager's lists.

### E2. Adding a setting takes about six edits, in one of four idioms

Factoring and duplication · high, as it taxes the settings rule · M, one table at a time ·
confirmed · re-read (the fallback, `write_table`)

- For each setting in `src/serve_settings.rs`: the array of keys (90-132), the struct, `Default`,
  `from_json`, `read_*`, `write_*` and `check`. The struct literal is written twice with the same
  fields: 190-196 and 263-269 for FLM, 349-363 and 467-481 for llama. The mechanical pass shows
  the same for Kokoro (595-606, 710-721), not re-read.
- Two parallel readers with the same five methods: `JsonFields`
  (`src/serve_settings.rs:1314-1374`) and `TomlFields` (`src/serve_settings.rs:1389-1452`).
- Round the lint: `RunPodSettings::checked` takes four numbers as `[Option<u32>; 4]` by position
  (`src/serve_settings.rs:939-947`), filled at 919-924 and 1011-1016. Swapping two compiles.
- Four idioms for bounds:
  - constants inline, with messages written by hand (`src/serve_settings.rs:88, 145, 149`);
  - `Bounded` constants and a loop (`src/serve_settings.rs:871-893, 988-1000, 1090-1110`);
  - the `limits!` macro, a line a limit (`src/serve_settings/runpod_limits.rs:11-79`), which is
    the right shape;
  - `CodeLimits` in SQLite's settings map, with camelCase keys, clamped when read and not refused
    (`src/turns/tools/code.rs:56-112`).
- Three models of who holds the settings: a copy in memory and `read_again`
  (`src/llama_serve.rs:183-194`, and the same in `flm_serve.rs` and `kokoro_serve.rs`); read from
  disk at each use (`src/runpod/mod.rs:202-208`, called from `src/runpod/watch.rs:318` and
  `src/runpod/tell.rs:105, 247`); read once at start (telemetry).
- **A silent fallback with a pod live.** `runpod::settings` ends in
  `.and_then(Result::ok).unwrap_or_default()` (`src/runpod/mod.rs:207`). `read_document` parses
  the whole file (`src/serve_settings.rs:1514-1523`), so a TOML typo in any table puts the
  watcher on the default `stuck_minutes`, `ready_minutes`, `pods_tried` and `at_once`, with
  nothing logged. The cap on money is safe: it comes from the stored approval
  (`src/runpod/watch.rs:368`). The mechanism is confirmed; the effect is suspected.
- **No lock on the config file.** `write_table` reads, changes and renames through a fixed
  `<file>.new` (`src/serve_settings.rs:1478-1512`), and has five writers. Two saves at once lose
  one. Whether the page ever saves two cards at once was not checked.
- ComfyUI's address, previews and hand-over live in `LlamaSettings`
  (`src/serve_settings.rs:310-321`) and are saved through llama-server's route
  (`src/llama.rs:387-418`).

**Change.** Make `limits!` general: one table macro (key, type, default, bounds, label) that
writes the struct, `Default`, both readers, the writer and the check. Have `runpod::settings`
answer its error, and the watcher keep the last good settings. A mutex round `write_table`.

**Fixed on `review-fixes`.** Only the two defects. The RunPod watcher goes by the settings it last
read well while the file can't be read, and leaves the pod as it is when it never could read them
(`src/runpod/watch/kept.rs`, `tests/server/runpod_config.rs`). `write_table` takes one lock from
its read to its rename, and writes through a file with a name of its own
(`src/serve_settings/saving.rs`). Still standing: six other readers of `runpod::settings()` take
the defaults silently (`src/runpod/tell.rs`, `src/runpod/tell/checkpoint.rs`,
`src/training/comfy.rs`, `src/training/mod.rs`, `src/runpod/mod.rs`); `write_key` has the fixed
`.new` name and no lock; and the finding itself.

**Fixed on `settings-table`.** The finding itself: each section of the config file is a table
(`settings!`, `src/serve_settings/table.rs`) in a file of its own, where a setting is one line that
writes the struct, `Default`, the reader, the writer and the check of its bounds. The JSON and the
TOML readers share one trait (`src/serve_settings/fields.rs`), and `RunPodSettings::checked`, with
its numbers by position, is gone. The file's keys, defaults, bounds and messages are as they were;
of several wrong settings, another may be named first. `src/serve_settings.rs` went from 1,936
lines to 621. Still standing: the three models of who holds the settings, the readers of
`runpod::settings()` that take the defaults silently, `write_key`'s fixed `.new` name, and
ComfyUI's settings in `LlamaSettings`.

### E3. Web search fails silently, or with a parser's message, at the provider's edge

Brittleness · high · S–M, piecemeal · a sub-reviewer's reading; `searx_json` re-read

- A change in DuckDuckGo's markup gives no rows, and the model is told "No results" with the step
  marked as done (`src/web/mod.rs:1735-1759, 1013-1036`). Nothing is logged.
- The bot check is known by two literals (`src/web/mod.rs:1068-1070`). If the challenge page
  changes, the five-minute pause never begins.
- `searx_json` never looks at the HTTP status (`src/web/mod.rs:906-917`), so a 403 or a 429
  surfaces as serde's "expected value at line 1".
- Falling back to DuckDuckGo is decided by `/healthz` alone (`src/web/mod.rs:675-686, 618-636`).
  A SearXNG that is up but can't search never falls back.

**Change.** Treat "200, no rows, and no marker of no results that is recognised" as a failure.
Check the status. Fall through to DuckDuckGo when a search fails. Report the engines that didn't
answer whenever the results are empty.

**Fixed on `review-fixes`.** Only the status: `searx_json` reports a status that isn't a success as
what it is, and says of a 429 that SearXNG or one of its engines limits how often it is asked
(`src/web/mod.rs`, `tests/server/searx_status.rs`). The rest of the finding stands.

### E4. The stand-ins accept nearly anything and exist in copies; the harness is copied too

Brittleness and duplication · medium-high · S each for strictness and helpers, M–L for sharing ·
a sub-reviewer's reading, with the spot-checks named

- Lenient stand-ins:
  - RunPod's records only the method and path (`crates/fake-flm/src/runpod.rs:45`). It never sees
    the `Idempotency-Key` that `src/runpod/client.rs:292` sends: the stand-in has no such string.
  - `tests/fake-podman` ignores most of `run`'s flags.
  - The real Podman is exercised only by 8 `#[ignore]`d tests, which CI's
    `cargo test --workspace` never runs (`.github/workflows/ci.yml:79`).
- Six copies of bind, spawn, URL and abort-on-drop, for example
  `crates/fake-flm/src/openai.rs:57-80` and `crates/fake-flm/src/runpod.rs:149-174` (both
  re-read by the reviewer). Five shapes of recorder and five ways to inject a failure. Only FLM's
  can script tool calls or faults.
- Services faked two or three times, in Rust and in TypeScript:
  - FLM: `crates/fake-flm/src/lib.rs` and `e2e/fake-flm.ts`;
  - LoraManager: `tests/server.rs:1173-1223`, `tests/server/save_lora.rs:14-139` and
    `e2e/fake-lora-manager.ts`.
- The wrapper script for the stand-in podman is written at `src/sandbox.rs:1658-1671`,
  `src/fetch.rs:786-799`, `tests/server.rs:6322-6339` and `e2e/backend.ts:266-273`. Only
  `src/commands.rs:60-77` has the fix for "Text file busy".
- Timing: a wait loop without an end at `tests/server/runpod_limits.rs:81-87`; checks that
  nothing happened after a fixed 200 ms (`tests/server.rs:10649-10651`); about 50 hand-rolled
  polls; a port bound, released and handed to a stand-in (`tests/server.rs:3562-3565`).

**Change.** One `serve()` helper and one recorder (method, path, headers, body) in the stand-ins'
crate. Stand-ins that refuse what the real service would. `eventually` and `never_within`
helpers. A small control route on the stand-in programs, so that the browser tests use them and
not their own.

**Partly done on `tests-off-the-clock`.** `serve()` (`crates/fake-flm/src/serve.rs`) binds, serves
and stops the six stand-ins of the crate and the tests' own little servers: ComfyUI, SearXNG,
DuckDuckGo, LoraManager, the maps' services and web pages. `Record` keeps what five of the six
were asked. Hugging Face's stand-in still keeps lists of its own, as do the tests' little servers.
Two use neither: the service that doesn't do as it should (`broken.rs`), which has to break the
rules of HTTP, and a search engine in `tests/server.rs` that takes a request and never answers.
RunPod's stand-in refuses
a pod asked for without an `Idempotency-Key` of its own, and makes one of a request that comes
twice. The stand-in podman refuses flags Nektar has never given, sizes and numbers that aren't, a
mount whose folder isn't there and a name that is taken. The podman wrapper is written once for the
Rust tests (`src/commands/testing.rs`). The waits are C12's. Still standing: the 8 tests that need
the real Podman, the services faked in Rust and in TypeScript, the control route, the ways to
inject a failure, which each stand-in still has of its own, and the wrapper in `e2e/backend.ts`.

**Looked at again on `long-tail`.** Only the crate's header changed: it says what all the stand-ins
are (`c39fd32d`). Hugging Face's stand-in keeps one list, of what it served by file and offset,
where `Record` keeps what was asked, so it is no copy. The ways to inject a failure stay each
stand-in's own, as they break different things.

### E5. Limits a user can run into are still constants

The settings rule · medium · S each once E2 is done · confirmed unless marked

| Where | Limit | Value |
|---|---|---|
| `src/sandbox.rs:149` | runs at once, over all chats; a third waits silently, holding its turn's lock on the container (`src/sandbox.rs:913-914`) | 2 |
| `src/sandbox.rs:1130-1131, 1117, 136` | CPUs, pids, `/tmp` and the out folder of a run (memory and scratch are settings) | 2, 256, 256 MB, 50 MB |
| `src/runner.rs:46` | a model's time to load | 600 s |
| `src/llama_serve.rs:29` | the wait for replies before a change of settings restarts the router under them | 300 s |
| `src/kokoro_serve.rs:27` | Kokoro's start, with the first pull of its image | 120 s |
| `src/turns/tools/image.rs:34` | a picture's time, given to `Comfy::wait` | 10 min |
| `src/comfy/client.rs:21-22, 138-149` | LoRAs listed, cut short without a note | 5,000 |
| `src/fetch.rs:39, 472-478` | an install's time; its container's memory, CPUs and pids | 300 s; 2 GB, 4, 1,024 |
| `src/repos.rs:29` | a clone's time | 120 s |
| `src/training/mod.rs:57` | trainings listed | 50 |
| `src/runpod/watch/ending.rs:11` | restarts of a stopped pod for its files | 1 |
| `src/hf/pull.rs:35` | retries a file | 5 |

From the sub-reviewers, not re-read:

- Web: 1 to 10 results, 10 pages, 3 MiB and 10 s a page, a cache of 10 minutes
  (`src/web/mod.rs:715, 217, 417, 423, 408`), and the tool's own six constants
  (`src/turns/tools/web.rs:41-56`).
- Manifests: 16 MB, 200 members (`src/manifests/mod.rs:31-35`).
- An answer: 3 installs, 3 clones (`src/turns/tools/install.rs:25`,
  `src/turns/tools/repo.rs:20`).
- Speech: `UNOPENED`, 2 minutes (`src/speech/session.rs:33`).

**Partly done on `settings-table`.** A picture's time, the answer's installs and clones, the
results of a search and what the model reads of a page and of a text file are settings (C11). The
rest of the table still stands, as do the other limits on the web, the manifests and speech. The
limits on how a service is run belong in the config file, where each is now one line (E2).

### E6. The layer above `Supervisor` is written three times, and readiness isn't pluggable

Duplication and factoring · medium · M, piecemeal; the probe first is S · confirmed

`src/llama_serve.rs` and `src/kokoro_serve.rs` share, but for names:

| Part | llama | Kokoro |
|---|---|---|
| `Mode` | `src/llama_serve.rs:36-43` | `src/kokoro_serve.rs:32-39` |
| `Status` | `src/llama_serve.rs:66-107` | `src/kokoro_serve.rs:59-97` |
| loading the settings | `src/llama_serve.rs:120-136` | `src/kokoro_serve.rs:108-124` |
| `url`, `is_managed`, `settings`, `read_again` | `src/llama_serve.rs:162-194` | `src/kokoro_serve.rs:141-171` |
| `status` | `src/llama_serve.rs:224-266` | `src/kokoro_serve.rs:185-238` |
| start, restart, stop | `src/llama_serve.rs:287-324` | `src/kokoro_serve.rs:248-277` |
| the head of `start` | `src/llama_serve.rs:358-379` | `src/kokoro_serve.rs:280-303` |

- `src/flm_serve.rs:88-133, 145-195, 227-252` has the same shape. Its start timeout is in
  `src/runner.rs:53`.
- Each has its own routes for status, saving and restarting: `src/routes.rs:548-605`,
  `src/llama.rs:341-453`, `src/speech/routes.rs:262`.
- `Supervisor` calls a server ready on a TCP connect alone (`src/supervisor.rs:324-335`). Kokoro
  needs an HTTP answer, so it adds a second state of its own: two `AtomicBool`s, and
  `busy.try_lock()` standing for "is starting" (`src/kokoro_serve.rs:52-54, 226-233, 328-349,
  359-361`), with a loop that polls every 50 ms (`src/kokoro_serve.rs:333-335`). `stop()` holds
  `busy` too (`src/kokoro_serve.rs:269-272`), so `unavailable()` reads a stop as a start.

**Change.** Give `Supervisor::start` a readiness probe, a port or an HTTP path. A generic
`Managed<S>` that owns the mode, the config file, the settings and their error, the supervisor
and `busy`; each runner supplies its command line and what counts as "runs as".

**Fixed on `server-components`.** `Supervisor::start` takes a `Ready`, a port or a page that must
answer with success (`src/supervisor.rs`), and Kokoro's start is ready by its voice list: its second
state went, and a stop no longer reads as a start. `Managed<S, P>` (`src/managed.rs`) owns the mode,
the config file, the settings and their error, the supervisor, the lock and the starts under way;
each of the three gives its command line, its own card and what counts as "runs as". What the cards
send is held by `tests/server/runner_cards.txt`. Left as they are: the three `Status` structs, whose
types are the page's and differ in their fields, and the routes, which differ in what they do before
a restart.

**Followed up on `long-tail`.** The wait for a start, that at launch included, is one for the
runners (`Managed::wait_ready`, `7b8dc6f9`). `Managed` also has where the server is: when something
else answers on the port Nektar picked, it takes one other (`d6924f38`), and the requests to
llama.cpp's router ask it at each request where to go and whether the router runs (`55f6b743`).

### E7. Two download mechanisms that exclude each other by asking, with a gap

Duplication and brittleness · medium · S–M · confirmed by reading · re-read

`src/pulls.rs` and `src/hf/pull.rs` each define `Phase`, `Snapshot`, `Job` and `State`, and the
same methods on their slot:

| Method | FLM's | Hugging Face's |
|---|---|---|
| `publish` | `src/pulls.rs:132-139` | `src/hf/pull.rs:134-141` |
| `subscribe` | `src/pulls.rs:305-314` | `src/hf/pull.rs:190-196` |
| `wait_idle` | `src/pulls.rs:350-359` | `src/hf/pull.rs:301-310` |
| `update` | `src/pulls.rs:362-368` | `src/hf/pull.rs:313-319` |

- "One download at a time" is two checks over two locks. FLM's asks `app.hf_pulls.is_active()`
  (`src/pulls.rs:177`), then awaits `flm list`. Hugging Face's asks
  `is_active_snapshot(&app.pulls.snapshot())` (`src/hf/pull.rs:201`), then awaits the
  repository's tree. Each checks only its own slot again (`src/pulls.rs:219`,
  `src/hf/pull.rs:237`), so two starts within those awaits both run.
- Snapshots travel as `Value`, and their phase is read by name (`src/pulls.rs:79-84`). That is
  T2, now with a second user.

**Change.** One `Downloads` slot holding the job, `removing` and `closing`, with a typed
`Snapshot` enum on the watch channel.

**Fixed on `review-fixes`.** Only the gap: both kinds take one turn (`Pulls::turn`) to see that no
download runs and to become the one that does (`src/pulls.rs`, `src/hf/pull.rs`,
`tests/server/one_download.rs`). Still standing: the removal slot is FLM's alone, and there is no
one `Downloads` slot.

**Fixed on `server-components`.** One `Downloads` on `App` (`src/downloads.rs`) holds the last
download of each kind, `removing` and `closing` behind one lock, and starting, following, stopping,
closing and waiting are written there once. A kind says what is its own through the trait `Pull`,
and its snapshot is a type on the watch channel, not a `Value`: a type for each kind and no enum of
the two, as nothing holds a snapshot of either kind. What is sent is held by
`tests/server/download_snapshots.txt`. Still so, as it was: a removal of one of FLM's models and a
download from Hugging Face don't wait for each other.

### E8. Three per-conversation folder stores hand-roll one lifecycle, and nothing collects orphans

Factoring and brittleness · medium · M, piecemeal · a sub-reviewer's reading; the id check,
`forget`, `clean_up` and `src/chat_bin.rs:44-77` re-read by the reviewer, the sweep's order
re-read again

- `folder()`, `forget()` and `clean_up()` are the same in `src/packages.rs:113-119, 182-205`,
  `src/repos.rs:451-457, 519-541` and `src/scratch.rs:22-57`. The `Staging` drop guard is written
  twice (`src/packages.rs:579-589`, `src/repos.rs:941-951`).
- Callers list the three by hand: `src/chat_bin.rs:50-54`, `src/store_routes.rs:345-361`,
  `src/lib.rs:819-822`.
- The bin's sweep purges the database first and removes the folders after
  (`src/chat_bin.rs:61-77`), and `clean_up` only sweeps the staging folders. A stop in between
  leaves `packages/<id>` (2 GB by default), `repos/<id>` and `scratch/<id>` for good.
- A fork of scratch copies straight into place (`src/scratch.rs:44`); the other two stage first.

**Change.** One `ConversationFolders` type (folder, staging, replace, forget, and
`clean_up(known_ids)`), held by each store and listed once on `App`.

**Fixed on `review-fixes`.** Only the orphans: after each sweep, at launch and hourly,
`forget_left_behind` removes the folders of chats the store has no more (`src/chat_bin.rs`,
`src/chat_folders.rs`, `tests/server/bin_leftovers.rs`). The rows still go first, as folders first
would cost a chat that can still be restored its files. The three stores still hand-roll one
lifecycle.

**Fixed on `server-components`.** `ChatFolders` (`src/chat_folders.rs`) is one store's folders: the
id's check, a chat's folder, the staging and its sweep, a fork's replacing and the removal. The
three stores hold one each and say how theirs is copied and what is swept (the trait `ChatStore`);
`App::chat_stores` lists them once, for the fork, the bin and the launch. Left as it is: a fork's
scratch folder is still copied straight into place, as one that breaks off keeps what was copied.

### E9. Guards copied and drifted

Duplication · medium · S · confirmed. The first point is also for the security review.

- "Is this address public" exists twice. `src/fetch_proxy.rs:580-644` has gained 192.88.99.0/24,
  6to4, IPv4-compatible, site-local and Teredo, and judges NAT64 by the address inside.
  `src/web/guard.rs:16-51` has none of that. A third list of ranges is in
  `src/telemetry/http.rs:156-175`.
- "A path stays inside its folder" is written about eleven times, three ways (a sub-reviewer's
  list): `src/packages.rs:333-335, 547-559`, `src/repos.rs:481-483`,
  `src/manifests/mod.rs:251-254`, `src/manifests/deno.rs:65-80`, `src/manifests/npm.rs:705-719`,
  `src/sandbox.rs:1358-1368`, and others.
- The test of a conversation's id is in five places: the three stores of E8,
  `src/sandbox.rs:808-811` and `src/store/conversations.rs:106-110`.

**Change.** `net::is_public`, with both tests' tables together, and a `paths` module with two
functions.

**Done on `long-tail`.** `is_public` (`src/net.rs`) is the one judge of an address, with a test over
every range (`28643c9b`). It refuses what either of the two did, but for NAT64's well-known prefix,
`64:ff9b::/96`, of which the caller says what it wants (`da18e144`): installs go by the IPv4 address
inside, as a network with IPv6 alone needs, and pages, downloads and the map's services refuse it,
both as before. Which is right for both is for the security review. What is refused now and wasn't
is [listed below](#what-a-user-or-a-client-would-notice-of-the-long-tail). `is_near` in
`src/telemetry/http.rs` asks something else, whether a trace goes to this machine or its network,
and stays.

`src/paths.rs` has the checks of a path, three and not two, as they differ in whether `./` and
leading up are taken (`7cef74f8`; the chat's tools, `68bec113`). They take and refuse what they did.
Two keep a loop of their own, as they answer the path they work out: `normal_path` in
`src/manifests/npm.rs` and `in_folder` in `src/sandbox/result.rs`. A message's id is checked by the
check of a chat's, with its length (`f1ece8aa`).

### E10. HTTP plumbing is redone per module, and only RunPod tolerates a missed poll

Duplication and brittleness · medium · M, piecemeal; the fix to `wait` is S · confirmed · re-read
(`Comfy::wait`)

- Eleven clients: `src/upstream.rs:72`, `src/runpod/client.rs:218`, `src/runpod/toolkit.rs:162`,
  `src/hf/hub.rs:48`, `src/comfy/client.rs:76`, `src/gpu.rs:37`, `src/kokoro_serve.rs:136`,
  `src/speech/mod.rs:74`, `src/web/mod.rs:478, 482`, `src/telemetry/export.rs:115`.
- "Send, status, bytes, JSON, an error in words" is written by hand in each:
  `src/runpod/client.rs:365-383`, `src/runpod/toolkit.rs:348-365`, `src/comfy/client.rs:447-460`,
  `src/hf/hub.rs:86-109`, `src/gpu.rs:112-121`, `src/web/mod.rs:906-917`.
- Two helpers for an error's chain: `src/upstream.rs:236` and `src/web/mod.rs:1523` (a
  sub-reviewer).
- ComfyUI is spoken to from two modules, each knowing `/queue` (`src/gpu.rs:44-50`,
  `src/comfy/client.rs:301-313`). Kokoro has two clients too.
- **One failed poll loses a picture.** `Comfy::wait` does `self.state(base, id).await?` in its
  loop (`src/comfy/client.rs:331-332`). A timeout or a reset during a job of several minutes ends
  the wait with an error and without `cancel`, so the turn fails while ComfyUI keeps the GPU. Its
  callers: `src/turns/tools/image.rs:297`, `src/apps.rs:561`. RunPod's watcher counts misses
  (`src/runpod/watch.rs:49, 541-548`).
- The watcher builds a new `RunPod` and `Toolkit`, and so a new pool of connections, every 10
  seconds (`src/runpod/watch.rs:291-297, 311, 552-555`).

**Change.** A small `http` module beside `send_traced`, with `describe`, `read_capped` and
`get_json::<T>() -> Result<T, Failed{status, why}>`. Have `Comfy::wait` tolerate a few misses in
a row, and cancel when it gives up. Move `gpu.rs`'s calls to ComfyUI into `Comfy`.

**Fixed on `review-fixes`.** Only the wait: `Comfy::wait`, now in `src/comfy/wait.rs`, asks again
after a poll that fails, five in a row at most, and stops the job on ComfyUI before it gives up.
Still standing: `cancel` returns silently at its first unanswered request, `pictures()` isn't asked
again, and the rest of the finding.

**Partly done on `server-components`.** `src/http.rs` has an error in words, a JSON body, an answer
read whole and one read up to a limit; ComfyUI, LoraManager, RunPod, AI Toolkit and the web search
read their answers through it, and each keeps its own words for one that didn't come (held by
`src/service_errors.txt` and `tests/server/service_errors.txt`). ComfyUI is spoken to from
`src/comfy/` alone: what `gpu.rs` asked is in `src/comfy/room.rs`. `cancel` and an ended job's
pictures are asked again, five times in a row at most. RunPod and the pods' AI Toolkit are asked
through one client for as long as the server runs. Still standing: Hugging Face's list, Kokoro's two
clients and the upstream's read their answers themselves, as each looks at the status or the stream
in a way of its own; there is no one `get_json` with an error type, as the texts differ by service.

**Left on `long-tail`** as it stands: Kokoro's two clients and Hugging Face's list each look at the
status or the stream in a way of their own.

### E11. Running a child under a time and size limit is written per module

Duplication and brittleness · medium · M, piecemeal · a sub-reviewer's reading unless marked

- `Fetcher::podman` and `image_exists` (`src/fetch.rs:272-293`) copy the sandbox's
  (`src/sandbox.rs:580-602`, re-read by the reviewer).
- The fetch image is built inline in the first install, with no timeout and no progress
  (`src/fetch.rs:297-331`). The sandbox's is built in the background, with its output kept
  (`src/sandbox.rs:675-741`).
- The same watching loop is at `src/fetch.rs:396-421` and `src/repos.rs:757-771`. Each tick is a
  full recursive `folder_size`, every 200 to 250 ms, over folders allowed up to 16 GB.
- `Running::drop` blocks a worker of the runtime for up to 30 seconds (`src/fetch.rs:658-681`;
  the sleep at 678 and `REMOVE_WAIT` confirmed by the reviewer). The sandbox uses a detached
  thread (`src/sandbox.rs:284-293`).
- Each install first prunes the shared download cache, keeping nothing back
  (`src/fetch.rs:355-360`, re-read by the reviewer). When the cache is over its size, one chat's
  install can delete the folder another chat's install is writing. Rare.
- `signal_group` is copied (`src/supervisor.rs:379-387`, `src/pulls.rs:400-405`). `flm pull` is
  spawned without the parent-death signal the supervisor sets (`src/pulls.rs:389-398` against
  `src/supervisor.rs:214-227`), so it outlives a killed Nektar. Suspected harmless.
- `git` is a bare `Command::new("git")`, never probed (`src/repos.rs:799`).

**Change.** A `podman.rs` (the command, whether an image exists, build, remove), one
`watch(child, deadline, size_fn)` whose interval backs off, and a set of the cache folders in
use.

**Partly done on `server-components`.** `src/podman.rs` has the command, whether an image is there,
its build and what removes a container, for the sandbox and the installs; how it is called is held
by `src/podman_calls.txt`, with the stand-in and not the real Podman. `Watch` (`src/child.rs`) is
the one loop: it waits four times as long as the last look took, two seconds at most, and never past
the time limit. `signal_group` is there too, once. The download cache is `src/fetch_cache.rs`, which
knows the folders installs are writing to and prunes none of them. Still standing: the installer's
image is built in the first install, with no time limit and no progress; `Running::drop` blocks, on
purpose, as its folders are removed when it returns; `flm pull` has no parent-death signal; and
`git` is never probed.

**Followed up on `long-tail`.** An install that can't start no longer holds a worker of the runtime
while it gives the download cache back (`c360ed6e`). The rest is left. A parent-death signal for
`flm pull` would be tied to the thread that started it, and could end a pull that is well; and a
`git` that isn't there is told by the run that wants it.

### E12. `sandbox.rs` and `web/mod.rs` are each several modules, with shared helpers inside

Factoring · medium · S each, mechanical · confirmed (`web` by a sub-reviewer)

- The code half of `src/sandbox.rs` holds six concerns:
  - the image, its build and status (558-741);
  - the container and the protocol of a run (842-1255), with `run_in` at 175 lines under an
    `#[expect(too_many_lines)]` (899-1077);
  - parsing tar and state (1259-1500);
  - the turn's folder (255-427, 803-838);
  - SELinux labels (430-500);
  - general helpers that others import: `folder_size` at 505, `link_tree` 526, `read_at_most`
    1306, `mime_for` 1546, `safe_name` 1588.
- Imports sideways: `src/repos.rs:26`, `src/packages.rs:20`, `src/fetch.rs:34`.
- A folder's size is written three times: `src/sandbox.rs:505`, `src/library.rs:340`,
  `src/disk_use.rs:249`.
- `src/web/mod.rs` is a half that searches and a half that fetches behind the guard, sharing no
  field (451-466 against 1077-1445). `MapServices` (`src/web/mod.rs:76-97`) is used only by the
  map tool.

**Change.** `sandbox/{mod,image,container,folder,result,label}.rs` and `fs_util.rs`;
`web/fetch.rs` and `web/search/…`.

**Done on `long-tail`.** `sandbox.rs` is `src/sandbox/{mod,image,container,folder,result,label}.rs`
(`0d4c948c`), and `web/mod.rs` is `src/web/{mod,fetch}.rs` and
`src/web/search/{mod,engines,found,searxng,duckduckgo}.rs` (`356a665e`), each a move alone. The
helpers others import are in `src/fs_util.rs`, but for `read_at_most`, in `child.rs`, and `spoken`,
in `num.rs` (`6a90414f`, `e3a172a8`). The three sizes of a folder aren't the same and stay:
`library.rs` answers none when a part can't be read, and `disk_use.rs` counts blocks on the disk, a
hard link once. `run_in` is still one long function under its `#[expect]`.

### E13. A package ecosystem has no shared shape

Factoring · medium · M, piecemeal · a sub-reviewer's reading, not re-read

- A fourth would touch about eight places: `src/fetch.rs:68-196`, `src/fetch_proxy.rs:61-88`,
  `src/manifests/mod.rs:39-119`, `src/packages.rs:28-45, 350-458`,
  `src/turns/tools/install.rs:31-38`.
- Wildcard arms would silently treat a new one as Node (`src/fetch.rs:100`,
  `src/manifests/mod.rs:116`, `src/packages.rs:297`).
- The state machine that keeps or drops a lock is written three times with different rules
  (`src/manifests/npm.rs:521-551`, `src/manifests/deno.rs:256-276`,
  `src/manifests/python.rs:644-669`).
- The policy on a lockfile's version differs by format. bun's has no check of the version, and
  passes a lock without `packages` vacuously (`src/manifests/npm.rs:1085-1090`). That one is for
  the security review.

**Change.** A descriptor for each ecosystem, from which those tables derive, and exhaustive
matches.

**Partly done on `server-components`.** `src/ecosystems.rs` has the languages and the package
managers, with one table each: a language's name, title, folder, place in the sandbox and manifests,
and a package manager's name, language and caches. The step, the tool's list of languages, the
search for a manifest in a folder and the sets on disk come from them, and the three wildcard arms
are gone: a new package manager has to say its language. Keeping or dropping a lock is written once
(`Lock::settle`); what is checked first is still each format's, as the rules do differ. Still
standing: the registries each reaches (`Registries::environment`, `src/fetch_proxy.rs`), the names a
model may give a language, and the sandbox's own scripts are lists of their own; and the policy on a
lockfile's version is as it was, bun's included.

**Left on `long-tail`** as it stands. A registry isn't a package manager's, as four share npm's, so
it doesn't belong in that table; and the sandbox's scripts are part of its image.

### E14. Errors are strings, and callers classify them by text

Brittleness · low-medium · S each, piecemeal · confirmed for the sandbox and RunPod; the others
by a sub-reviewer

- The sandbox classifies its own error with `why.starts_with(NO_ROOM_SAID)`
  (`src/sandbox.rs:878`).
- Clone finds "too large" by a message's prefix (`src/repos.rs:822-833`), and
  `src/packages.rs:319-328` looks for `--no-build` in uv's output.
- With no error enum, RunPod nests two channels: `Done = Result<Result<(), String>, Error>`
  (`src/runpod/watch.rs:336`). `Ok(Err(..))` appears 28 times across `watch.rs`, `ending.rs` and
  `train.rs`.
- Statuses are matched as string literals: the pod's `"EXITED"`, `"ERROR"`, `"RUNNING"` and
  `"TERMINATED"` (`src/runpod/watch.rs:395-404, 436-442`, `src/runpod/client.rs:88`), and AI
  Toolkit's (`src/runpod/train.rs:192, 235-258`). `Stock`, in the same client, has an enum with
  `Unknown`.
- Across the whole server there are 212 `Result<_, String>` signatures and 199 `Err(format!(..))`,
  and no error crate.

**Change.** Enums where a caller branches (`RunError`, `CloneError`, `PodStatus`, `JobStatus`),
following `HubError`, `StartError` and `Failed`, which do this already.

**Partly done on `typed-reads`.** The four enums are there: `RunError` (`src/sandbox/error.rs`),
`CloneError` (`src/repos/error.rs`), and `PodStatus` and `JobStatus` (`src/runpod/statuses.rs`),
which keep a word Nektar doesn't know. It is treated as before, a pod as one that starts or runs
and a training as one that waits, and is named in the log and in why the pod or the training was
given up (`tests/server/unknown_statuses.rs`). Still standing: the look for `--no-build` in uv's
output, which has no other sign of it; RunPod's nested `Done`; and the signatures with a `String`
that no caller branches on.

**Partly done on `long-tail`** (`a508e812`). RunPod's nested `Done` is one error with two cases
(`Undone`, `src/runpod/watch.rs`). `Trainer::look` still nests, as its callers look at the status
inside. The look for `--no-build` and the `String` errors no caller branches on stay.

### E15. Smaller points

Residue · low · S each

- RunPod. The one base model is in two tables: `src/runpod/watch.rs:75-79` (with 26.3 GB written
  in) and `src/training/comfy.rs:32`. "$0.13 a day" is in a message to the model
  (`src/runpod/tell.rs:221`). The watcher's `JoinHandle` is kept only to abort it
  (`src/lib.rs:602, 652`), so a panic would stop the tending unseen; no `unwrap` or `expect` was
  found in `runpod/` or `training/` outside tests, and the lease at RunPod bounds the damage.
- Speech (a sub-reviewer). `make` takes 9 parameters under an `#[allow]` without a reason
  (`src/speech/mod.rs:225`), against the lint rule. Both callers build the same kit
  (`src/speech/routes.rs:117-144`, `src/speech/session.rs:103-141`). There is a third splitter of
  SSE lines (`src/speech/session.rs:213-223`).
- Tauri (a sub-reviewer). `take_file` reads up to 64 MB synchronously in a command that isn't
  async (`src-tauri/src/files.rs:66-101`). The gating by platform is half applied.
- The head of a route, `json_body` then `parse` then `failure`, is repeated per handler
  (`src/training/comfy.rs:148-154`, `src/training/mod.rs:359-365`).
- `/web/search` and `/web/page` have no caller in the product, and limits that differ from the
  tool's (`src/routes.rs:694-711`, a sub-reviewer).
- The crate `fake-flm` now holds six services under a header that describes one.

**Done on `long-tail`**, but for what is named. What Nektar knows of a base model is one table
(`src/training/base_models.rs`, `4085a7ef`). A step of the pods' watcher that panics is one that
failed: the log and the card say it, and the next step comes (`a17d955a`, `b17f3741`). Speech is set
up in one place for both callers (`851031b0`), and a spoken reply's events are read by the reader
the Responses API has (`bef3284a`). `take_file` is async (`8a6ca50a`; the desktop app's tests were
not run). The trainings' and the pods' routes read what they are sent in one call (`201be389`), and
`fake-flm`'s header describes all its stand-ins (`c39fd32d`). Left: "$0.13 a day", which is in the
code once, and which to work out would change what the model is sent; `/web/search` and `/web/page`,
which tests use; the gating by platform in the desktop app, as the server inside it runs on Linux
alone and the finished gates couldn't be tried; and `flm.rs`, which still splits events itself, as
it also reads one the stream broke off in.

## P. The page's state, data and API layer, and its tests

### P1. Settings are a whole-object write from a copy loaded once, so pages overwrite each other

Brittleness · high · S, S and M, each on its own · confirmed on both sides for settings, and
re-read; suspected for skills and prompts, whose server side was not read

- `lib/settings.svelte.ts:356-378` puts the whole `current` snapshot on any change.
- `src/store/mod.rs:302-316` replaces the whole `page` value, with no merge and no version.
- `web/src/main.ts:31-37` loads the settings once. `web/src/App.svelte:103-107` reads only the
  conversations, the projects and the bin again on focus.
- The writes are frequent and unasked: every chat viewed sets `settings.recentChats`
  (`lib/chat-switch.svelte.ts:22-30`), opening a project sets `openProjects`, and the engine's
  poll can set `settings.model` to null (`lib/engine.svelte.ts:55-59`).
- Skills and prompts have the same shape: loaded once, and a whole-object `putSkill(snapshot)`
  (`lib/skills.svelte.ts:55-57, 79-86`; `lib/prompts.svelte.ts:24-42`).
- Documents do it properly already, with `base_version` (`lib/doc-store.svelte.ts:69-76`).

**Why it matters.** Change a limit on the phone, then click another chat in the desktop page
that has been open since morning, and the desktop's old copy silently puts the limit back.

**Change.**

- S: send only the changed keys (the effect works out `changed` at
  `lib/settings.svelte.ts:363-365`), and have the server merge them.
- S: read the settings again on focus, when no write of them is queued.
- M: move what belongs to one device (`recentChats`, `openProjects`, the fold flags,
  `monitorTab`) out of the shared value.

**Fixed on `review-fixes`.** `PATCH /store/settings` sets the keys it is sent and leaves the rest,
in one transaction (`src/store/mod.rs`, `tests/server/settings_merge.rs`). The page sends only what
it changed, keeps a change unsent until a write that held it succeeds, and reads the settings again
when its window gets focus (`lib/settings-sync.ts`, `lib/settings-sync.svelte.ts`,
`e2e/settings-sync.spec.ts`). Still standing: the per-device state kept in the shared settings
(`recentChats`, `openProjects`, the fold flags), which now also follows from one device to the next
on focus; and skills and prompts are still written whole.

**Followed up on `long-tail`.** A page that comes to the front while its own change is on its way
reads the settings once that is saved (`a1417c17`), and of two such reads the later one's answer
stays (`10b8308f`).

### P2. Every limit lives in about six places across two languages, joined by a string key

Duplication and brittleness · high · M, by group · confirmed

- In `lib/settings.svelte.ts`: the interface (18-144); 31 objects of bounds commented "as the
  server keeps them" (146-204); `DEFAULTS` (221-282); and a line of validation a key in
  `loadSettings` (286-354).
- Each limit has about ten lines of input markup too, for example `lib/SandboxCard.svelte:96-106`.
- The server reads the same key by string, with its own default and clamp
  (`src/turns/tools/code.rs:57, 87-101`); it has 27 `from_settings` sites.
- The file was 83 lines at `8be8b9f7` and is 379 now. Nothing ties the two sides: a renamed key
  silently falls back to the default.
- Other copies by hand of the server's constants: `lib/prompts.svelte.ts:18-20` (the steering
  text), `lib/kokoro-serve.svelte.ts:39`, `lib/store-api.ts:425`,
  `lib/skills.svelte.ts:35-38, 148-164`, `lib/projects.svelte.ts:132`, `lib/files.svelte.ts:15`.

**Why it matters.** The rule that every limit is a setting means this list only grows.

**Change.** One table a limit on the server (key, default, least, most), written into
`server-types.ts` as `COMPACT_AT` already is (`src/page_types.rs:172`). The page then derives its
defaults and validation in a loop, and draws one `LimitField` (U2).

**Fixed on `settings-table`.** The page's defaults, bounds and check of what is stored come from
`LIMITS` in `server-types.ts`, in a loop (`lib/limits.ts`), and a key the server doesn't declare is
a type error. The objects of bounds and the lines a key in `lib/settings.svelte.ts` are gone. Still
standing: the last bullet's other copies of the server's constants, and the config file's bounds on
their cards (`lib/RunPodLimits.svelte`, `KEEP_FROM` in `lib/ComfyCard.svelte`,
`lib/kokoro-serve.svelte.ts`).

### P3. A page left open on a chat goes stale, and sending from it silently starts a branch

Brittleness · medium, high if the phone is used daily · S · confirmed by reading both sides ·
re-read

- The open conversation is joined or caught up only when `store.cur` changes
  (`views/Chat.svelte:50-58`), or while its queue has items (`lib/queue.svelte.ts:273-303`).
- `openConv` returns early for the same id (`lib/convs.svelte.ts:371-374`), and focus doesn't
  load it again (`web/src/App.svelte:103-107`).
- A new question takes its parent from the last message the page has
  (`lib/convs.svelte.ts:212-219`), and the server saves it under whatever parent it is given
  (`src/store/conversations.rs:358-401`).

**Why it matters.** A second device shows an old thread, and the next message forks the chat
without saying so.

**Change.** On focus or on becoming visible, when idle and with nothing queued for the chat,
call `catchUp(conv)` and `joinTurn(conv)`, which exist (`lib/chat.svelte.ts:536-574`). The server
could also refuse a "send" whose parent isn't the leaf.

**Fixed on `review-fixes`.** When the window gets focus or the page is shown again, a page that is
idle in the open chat reads it again, adds what it lacks and follows a reply being written there; a
draft, a question being changed and the reader's place stay (`lib/chat-catch-up.ts`,
`lib/chat-catch-up.svelte.ts`, `e2e/stale-chat.spec.ts`). Still standing: a message sent in the
moment between the focus and the read's answer takes the old parent; and the catch-up only adds, so
an edit, a delete or a branch switch made elsewhere isn't shown.

### P4. Three reconnection loops for event streams; only the turn's survives a silent connection

Duplication and brittleness · medium · S–M · confirmed and re-read (the jobs' loop); the hang
itself is suspected

- The turn's: `lib/chat.svelte.ts:186-203, 317-364` resumes by id, backs off, has a watchdog of
  25 quiet seconds and wakes when the page becomes visible.
- The jobs': `lib/jobs.svelte.ts:38-65` resumes and backs off only, with a signal that can never
  abort (line 47), no watchdog and no waking.
- A download's: `lib/http.ts:96-130` retries every 3 seconds, with no watchdog.
- On top of the third, two near-copies follow a download: `lib/model-library.svelte.ts:14-24,
  85-124` and `lib/llama-models.svelte.ts:18-22, 58-89`. The predicate and `pullPercent` are the
  same.

**Why it matters.** A half-open socket (a phone asleep, a laptop's lid) freezes a background
picture job or a download's bar until the page is loaded again, and each fix has to be made
three times.

**Change.** One `followStream` in `http.ts` (an optional id to resume from, backing off, a quiet
timeout, waking on visibility, a 404 meaning gone), used by all three; one `followPull` for the
two downloads.

**Done on `long-tail`** (`58111499`). `followStream` (`lib/follow-stream.ts`, a module of its own
and not in `http.ts`) follows a turn, a job and a download as the turn's loop did: it goes on after
the last event with a number, waits longer after each try, lets go of a connection silent for 25
seconds, doesn't wait once the page is shown again, and takes a 404 for gone. The two downloads are
followed by `pullFollower` (`lib/pulls.ts`). The server's comments that keep a stream open count as
a sign of it now; a stream that has said only that it is there, and had no event yet, is asked for
again (`e10a62f0`), as the server may have forgotten the turn. A download the server lists but has
no stream of is asked for once a second (`10b8308f`).

### P5. Hand-written wire types: none retired, more added, no exhaustiveness on unions

Brittleness · medium · M, piecemeal · confirmed

- All 20 interfaces that T2 listed are still in `lib/api.ts:61-299`, with `Voices`,
  `PodApproval` and `ArrivedNote` added (`lib/api.ts:415-418, 486-505`).
- `lib/doc-store.svelte.ts:27-133` is new since then, with 11 wire types written by hand.
- `Msg` grew from 22 to 33 fields (`lib/convs.svelte.ts:110-174`), and the generated file still
  imports it from the page (`lib/server-types.ts:4`).
- The generated exports went from 31 to 99, so newer features (memories, RunPod, files) did it
  the right way. Practice is mixed.
- The 136 `as` casts are mostly `$state` initialisers. The real escape is `getJson<T>` and
  `.json()` typed by assertion (`lib/http.ts:37-47`, and about 40 sites in `store-api.ts`).
- Drift is already patched as it is met, where things are loaded: `lib/skills.svelte.ts:56`,
  `lib/projects.svelte.ts:62`, `lib/memories.svelte.ts:52`.
- The kinds of step are listed by hand in a validator (`lib/import.ts:46-68`), and there is no
  `never` guard anywhere in `lib`.

**Why it matters.** A renamed field is a silent `undefined`. A new kind of step compiles, draws
nothing, and is dropped on import.

**Change.** T1 and T2 as written, with the rule that a new route's reply is a ts-rs struct, and
one exhaustive `switch` over `Step['kind']`.

**Partly done on `typed-reads`.** A new kind of step is a type error in three places until it is
dealt with: where a step is drawn (`lib/TurnStep.svelte`), where it is said in a few words
(`stepDetail` in `lib/turn-work.ts`), and in the importer's table of what each kind must have
(`lib/import.ts`). The importer is tested with a stored step of every kind. `Msg.finish` is the
server's `Finish`. Retired for generated types: all of `lib/doc-store.svelte.ts` but `Draft`, which
is the page's own, and in `lib/api.ts` the files and repositories a llama.cpp model is added from,
its facts, `KvCache`, `ModelRemoval`, `Sampling` and `Voices`. Still standing in `lib/api.ts`:
`Model`, `LlamaModel`, `LlamaListing`, `LlamaRunOptions`, `LibraryModel`, `ModelLibrary`, `Turn`,
`PromptParts`, `SamplingListing`, `PodApproval`, `ArrivedNote` and `WebProviders`, most of which
the server builds as JSON by hand; `Msg` and the conversations' types; and `getJson<T>`.

**Added on `long-tail`.** A new kind of event of a turn's or a job's is a type error where the page
takes them up (`47e6f36b`); one from a newer server is passed over as before. What the note above
lists in `lib/api.ts` is as it was, in the modules that file was split into (P13).

### P6. Browser tests pace "while it answers" by wall clock

Tests · medium · S each · the pattern confirmed; as the cause of X2, suspected

- The stand-in's "slow" reply is 200 pieces at 20 ms, about 4 seconds
  (`e2e/fake-flm.ts:9, 341, 419, 484-494`). There are 78 uses of it or of `flm.delay`, over 10
  specs.
- `e2e/queue.spec.ts:44-58` has to queue inside that window.
- Expects with a timeout of 20 seconds, inside tests whose whole budget is 20:
  `e2e/queue.spec.ts:154, 239`, `e2e/sandbox.spec.ts:737, 765`,
  `e2e/skill-images.spec.ts:471, 506`. The config is `web/playwright.config.ts:11-13`: fully
  parallel, no retries, a debug-build server a test.
- X2's skills test still loads the page again straight after an edit debounced by 250 ms
  (`e2e/skills.spec.ts:57-65`; the debounce is at `lib/skills.svelte.ts:117-121`). The write now
  goes out on `pagehide` (`web/src/App.svelte:108`), but it races the new page's first GET. A
  newer test in the same file, at about 500-508, polls the server first; this one doesn't.
- Three training tests need 60 to 90 seconds because the server looks at a pod every 10 seconds,
  a constant (`e2e/training.spec.ts:56, 208, 266`).

**Change.** A gate on the stand-in (`hold()` and `release()`, as `lib/files.test.ts` does). Poll
the store before loading the page again, or show "saving" on the page. Make the pod's interval a
setting, or read it from the environment.

**Fixed on `tests-off-the-clock`.** The stand-in FLM holds a reply after some pieces until the test
lets it go on (`hold`, `more` and `release` in `e2e/fake-flm.ts`), and sends one at once otherwise.
Two specs still pace it, as they are about a reply that grows: `scroll.spec.ts` and
`chat-paging.spec.ts`. Before a test loads the page again, or opens another, it asks the server
whether what it changed is saved (`e2e/saved.ts`), X2's skills test among them. The server reads how
often it looks at a pod from `NEKTAR_RUNPOD_EVERY_MS`, ten seconds without it, and the tests move
the page's clock past its own five seconds (`e2e/page-clock.ts`): the training tests take about
three seconds each. Of the 39 expects that waited ten seconds or more, 5 are left, each for something that
takes that long: `uv` run for real (`sandbox.spec.ts`, two), the stand-in build of the sandbox (two)
and a model that asks for two seconds' patience (`chat.spec.ts`). Of the 7 fixed waits one is left,
in `files.spec.ts`: a finger that moves selects nothing, and there is no sign of nothing. Not done:
"saving" shown on the page.

**Followed up on `browser-test-follow-ups`.** That work had hidden two things. Nothing arrived
around a stop any more, so the tests that stop a reply now let it `trickle()`: a word at a time, but
never its last. And the page's clock was moved until a text showed, so a page that asked about a pod
once a minute passed: `learns` now fails when two of the page's pauses go by without a look, and a
rented pod's line, and the answer to ending it, are checked with the clock stopped.

**Followed up on `long-tail`.** Four tests of `projects.spec.ts` and `skills.spec.ts` read a reply,
or loaded the page again, before what they were after was there, and failed on a busy machine; they
wait for it (`1de49177`, `a69cd207`, `c8c3ac3f`). The test of the settings read again no longer
comes back until the page reads (`a1417c17`).

### P7. `convs.svelte.ts` does four jobs and keeps four copies of a conversation in step

Factoring · medium · S–M, piecemeal · confirmed

In `lib/convs.svelte.ts`:

- It is the module of the page's message types (35-209): 34 of its 72 importers use
  `import type` only.
- It holds pure operations on the tree (221-243, 660-805), the list with its optimistic overlay
  of `pending`, `writing` and `gone` (245-342), and opening and saving (371-427).
- `copiesOf` (583-586) exists because the same summary lives in `store.cur`, `store.answering`,
  `pending` and `store.convs`.
- The summary's fields are spelled out in five places: 272-292, 493-494, 758-771, and
  `lib/bin.svelte.ts:42-50, 73-76`. The last commit added `memories` to two of them.
  `renameListed` (493-494) now leaves out `speak` and `memories`, which is harmless only because
  the server uses `COALESCE` (`src/store/conversations.rs:335-337`).
- Four clones of `chooseX` (433-474).

**Change.** Split it into `conv-types.ts`, `conv-tree.ts` (pure) and the store; one
`setChatOption`; one `summaryOf(ConvSummary)` used everywhere.

**Done on `long-tail`.** The types are in `lib/conv-types.ts` (`284da16d`) and what is done to a
conversation's branches in `lib/conv-tree.ts` (`4dc7c27d`), tested in `7c4ea956`. A chat's options
are set in one place, and `summaryOf` is the one list of what a summary holds (`3ae36917`), but for
a rename from the list, which leaves out the options another page may have changed since the list
was read (`522a236a`). `copiesOf` stays: the copies are the store's design, not the module's size.

### P8. `chat`, `queue` and `jobs` import each other and coordinate by polling `chat.busy`

Factoring and brittleness · medium · S–M · confirmed; the failure a user would see is suspected

- Cycles at run time: `lib/chat.svelte.ts:23, 35`, `lib/queue.svelte.ts:7-16`,
  `lib/jobs.svelte.ts:6`.
- Polls with a budget that give up silently, in `lib/chat.svelte.ts`: 552-556 (10 times 200 ms),
  582-585 (100 times 20 ms), 640-643 (50 times 100 ms).
- `lib/files.svelte.ts:150-154` polls by animation frame, for up to 5 seconds, for a chat to
  open.
- `afterSaves` races the saves against 3 seconds (`lib/chat.svelte.ts:393-394`).

**Why it matters.** When a budget runs out, the queued reply or note is simply not followed, and
the reply looks stuck until the chat is opened again.

**Change.** A `whenIdle()` promise resolved in `finish()` (the pattern is there as
`turnStarted()`, `lib/chat.svelte.ts:84-85`); a `goToChat(id)` that answers `openConv`'s promise;
move `place`, `known` and `catchUp` into a module both sides import.

**Done on `long-tail`** (`96618ef8`, `5bd445ac`). `lib/turn-state.svelte.ts` holds what the page is
busy with, and `turnOver()` settles when that ends. A queued message's reply and a note's answer
wait for it without a budget, and each turn is followed once. A turn listed before its question is
saved is followed at its first event. The watch on the queue (`lib/queue-watch.svelte.ts`) and that
on the pictures made in the background are effects of the state they are about, so nothing has to
start them. `goToChat` answers when the chat is open. `chat`, `queue` and `jobs` no longer import
each other in a circle, nor does any other module of `lib`, but for the two components that draw
JSON within each other. The failure that was suspected is confirmed: the tests of the order of
events (`lib/chat.test.ts`) fail on the polls.

The defects of the queue found on the way are under "Found while fixing". Left: the queue's look at
the server each second, as the server tells a page nothing of a queue; and the 3 seconds
`afterSaves` gives the saves, which bound a wait for a server that doesn't answer.

### P9. The stores that matter most have no unit tests

Tests · medium · S each · confirmed

- 7 of 46 `.svelte.ts` modules have a test. `convs`, `chat`, `queue`, `drafts`, `settings` and
  `projects` have none.
- Tests of stores are feasible: `lib/store-writes.test.ts` and `lib/files.test.ts` do it, the
  second with five `vi.mock`s.
- Deterministic logic without a test: splitting and deleting branches
  (`lib/convs.svelte.ts:223-238, 672-740`); applying events, and `place`
  (`lib/chat.svelte.ts:225-305, 613-621`); the sidebar's overlay (`lib/convs.svelte.ts:309-320`);
  migrating the settings (`lib/settings.svelte.ts:286-354`).

**Change.** It follows from P7: once taken out, these are table tests.

**Done on `long-tail`** (`7c4ea956`, `5bd445ac`, `63abb18e`). There are tests for the tree of a
conversation, a turn's events, the queue's order and what steers, the drafts, the sidebar's list,
and the settings as stored. Not tested by themselves: the stores that only ask and show (`memories`,
`skills`, `runpod`, `bin`, `web-providers`), whose tests would restate them, and which the browser
tests cover.

### P10. About fifteen load stores re-implement the same shape, with drift

Duplication · medium-low · S, piecemeal · confirmed; the flicker in projects is suspected

- The serve trio: `lib/flm-serve.svelte.ts:14-63`, `lib/llama-serve.svelte.ts:30-85`,
  `lib/kokoro-serve.svelte.ts:41-95`. FLM's has `restarting` where the others have `busy`, and
  doesn't load again after a failed save (`lib/flm-serve.svelte.ts:38-46`).
- `lib/remote-api.svelte.ts:35-52` against `lib/runpod.svelte.ts:137-153`: one loads again on a
  failure, the other doesn't.
- "The latest wins" counters are rolled by hand six times: `lib/convs.svelte.ts:268-269`,
  `lib/bin.svelte.ts:26`, `lib/memories.svelte.ts:42`, `lib/runpod.svelte.ts:30`,
  `lib/context.svelte.ts:32`, `lib/files.svelte.ts:42`.
- The counter is missing where an optimistic list is loaded again on focus
  (`lib/projects.svelte.ts:59-70`), and in the Monitor's poll every second, which can overlap
  (`lib/monitor/monitor.svelte.ts:34-51`).
- `e instanceof Error ? e.message : String(e)` appears 55 times in 39 files, with four private
  helpers (`lib/chat.svelte.ts:128`, `lib/queue.svelte.ts:49`, `lib/memories.svelte.ts:39`,
  `lib/doc-store.svelte.ts:188`).
- `sleep` is in `lib/util.ts:39`, and is written inline six more times.

**Change.** `errorMessage(e)` in `util.ts`, which is mechanical; a
`serveStore({ status, save, restart, afterStart })`; a small `latest()` guard.

**Done on `long-tail`.** `errorMessage`, `sleep` and `latest` are in `lib/util.ts` (`73f231dd`,
`9cf92640`), and the list of projects has the guard it lacked. The three servers' stores are uses of
`serveStore` (`lib/serve-store.ts`, `94627665`), which sends one save after another; what waits is
sent as the page is left, and isn't sent at all once a newer save overwrites it (`c8112821`). A save
whose predecessor left no status is sent, or says why not, and a save clears only the errors the
user had seen when they made it (`0f1f09cd`). The Monitor's poll has no guard: with one, a server
slower than a second would show nothing, as each answer would be overtaken, and an old answer there
is replaced within a second. Five places say nothing where an error isn't an `Error`, and keep doing
so. The stores' other differences are kept, in a table
[below](#left-for-the-round-on-the-components).

### P11. The browser-test harness copies its stand-in starter five times, with gaps

Tests and duplication · medium-low · S for the helper, S–M for the queue, L to share the Rust
stand-in · confirmed; leaked processes are suspected

- `e2e/backend.ts:94-124, 131-161, 163-188, 192-218, 229-257` are the same spawn, announcement,
  timeout and stop. None listens for `error` or `exit`, and none kills the child when it times
  out. Doc comments with nothing under them are at 126 and 259-265.
- `e2e/fixtures.ts:109-118, 128-139, 157-166` have no `try`/`finally`, so a backend that fails to
  start leaves its stand-in running.
- `e2e/app/fixtures.ts:76-98` lists the environment again, and lacks the "never the real Hugging
  Face or RunPod" overrides of `e2e/backend.ts:306-326`.
- `e2e/fake-flm.ts` (502 lines) is a second stand-in for FLM beside `crates/fake-flm/src/lib.rs`
  (690 lines), with the same header. It has 16 one-off knobs (184-227), a ladder of branches
  whose order is the precedence (352-414), and it matches the server's prompt wording by
  substring (327-329, 354, 417).

**Change.** `startStandIn(command, args, pattern)` and one shared safe environment; one queue of
scripted tool calls in place of the knobs; driving the Rust stand-in is not urgent.

**Partly done on `tests-off-the-clock`.** `startStandIn` (`e2e/stand-in.ts`) starts every stand-in
that is a program, and nektar-server. One that can't be started, exits, or doesn't say in ten
seconds where it answers is stopped, and the error has what it printed. The fixtures stop what they
started whatever happens after (`whileRunning`, and `try` and `finally` in the desktop app's). The
environment is written once (`e2e/environment.ts`), and the desktop app's tests have it too, with
the overrides they lacked; those tests weren't run, only type-checked. A failed test keeps the log
of the server its fixture started, in the browser tests: not that of the desktop app's server
elsewhere, nor of the one `served-elsewhere.spec.ts` starts itself. Still standing: the stand-in
FLM's one-off knobs and its ladder of branches, and the second stand-in for FLM, in Rust.

**Followed up on `browser-test-follow-ups`.** The desktop app's tests no longer start their D-Bus
session, or a second server, outside the `try` that stops it, and a program that doesn't stop when
asked is killed after five seconds (`e2e/stand-in.ts`). The changes to the desktop app's tests are
type-checked only. `e2e/environment.ts` says which services it doesn't stand in for.

Sound as it is: each test is isolated, with its own server, its own data folder, port 0 and a
scrubbed environment.

### P12. Chat-thread specs are bound to class names, tag names and order

Tests · medium-low · S–M, a spec at a time · confirmed

- 296 distinct CSS selectors. The most used: `.md` (84 uses), `.msg-asst` (41), `.msg-user` (39),
  `.msg-stats` (36), `.navsession` (34).
- Tied to tags and order: `e2e/sandbox.spec.ts:105, 169, 705` (`span` first, `summary small`,
  `.codeblock` nth 1) and `e2e/edit.spec.ts:21`.
- The shared helpers are four functions (`e2e/helpers.ts:122-145`), against 120 local helper
  functions in the specs.
- Newer specs go by role (`documents.spec.ts` has 95 role locators to 8 CSS ones), so this is
  the older chat specs' debt.
- Exact copy-paste between specs is low: 80 lines of 14,000.

**Change.** A small `chat` page object in the helpers (replies, questions, a step's title, the
stats), and accessible names on the thread's parts.

**Partly done on `tests-off-the-clock`.** The five most used selectors, and those by tag and order
named above, are behind `e2e/chat.ts`. A question, a reply, its answer and its statistics have a
role and a name on the page. A step's title, the results of one that opens, a question with its
buttons, and a chat's row in the sidebar are still found by class or tag, in that one file. The
results of a step that is a line are found by tag in the specs (`step.locator('small')`, in
`sandbox.spec.ts`, `turn-steps.spec.ts` and `web-search.spec.ts`). A few uses of the five are left
in the specs too: where a selector is read inside the page or names a state (`.msg-asst.live`), and
in `edit.spec.ts` (`.md strong`), `phone.spec.ts` (`.md .tablewrap`), `projects.spec.ts` and
`rename.spec.ts` (`.navsession`). By one count of the selectors given to Playwright, 857 uses are
left of 1,144, and 296 different ones of 308: the long tail, each used once or a few times, stands.

**Followed up on `browser-test-follow-ups`.** A role and a name find less than a class did, and two
checks had stopped failing. What the page holds but hides wasn't found, so "no replies" passed with
old ones left in the hidden thread: `e2e/chat.ts` finds hidden parts too. And only the answer has the
name, so other text in a reply with steps went unseen: `expectOnlyAnswer` counts it.

### P13. `api.ts` is still the catch-all, and the API layer takes its types from the stores

Factoring · low-medium · S, mechanical, after P5 · confirmed; the keepalive limit is suspected

- `lib/api.ts` grew from 418 to 593 lines and covers 11 areas.
- `lib/store-api.ts` writes `postJson` again three ways (`write` at 67-75, `exchange` at 313-320,
  and inline at 163-170, 222-228, 275-282 and 287-294), and imports wire types from six stores
  (2-16).
- Components call the API and assign a store's state themselves, for example
  `lib/TrainingFiles.svelte:77` (see U5).
- A write to the store is `keepalive` when its body is under 60 KB (`lib/store-api.ts:73`).
  Browsers cap the bodies of keepalive requests in flight at about 64 KiB in all, so two
  middling writes at once can still fail.

**Change.** Split it by area, beside each store; `getJson` and `postJson` throughout.

**Done on `long-tail`** (`3d3c2d00`, `7991db8d`). `api.ts` is gone, for ten modules by area:
`models-api`, `flm-models-api`, `llama-models-api`, `servers-api`, `speech-api`, `runpod-api`,
`trainings-api`, `monitor-api`, `web-api` and `sandbox-api`. `store-api.ts` asks through `getJson`,
`sendJson`, `postJson` and `postFile`, and takes the documents' types from the server's; `Prompt`,
`Project`, `Skill` and `Settings` are still the stores' own, imported as types only. Left:
`store-api.ts` is one file; the components that call the API themselves (U5); and the limit on
`keepalive` bodies, which is still only suspected.

### P14. Two thirds of the non-null assertions do nothing

Residue · low · S · confirmed that the flag is off; the cost of turning it on is suspected small

- `web/tsconfig.json` doesn't set `noUncheckedIndexedAccess`. 69 of about 105 `!` in `src` are
  `x[i]!`.

**Change.** Turn the flag on: the code is already written for it, and the assertions would then
mean something.

**Done on `long-tail`** (`aed24253`). The flag is on, for the browser tests too. It found one place
in the page and 28 in the tests, all fixed without an assertion.

### P15. Small residue

Residue · low · confirmed

- The time of day is formatted in four places: `lib/chat-list.ts:20`, `lib/ChatFiles.svelte:41`,
  `lib/FilesList.svelte:45`, `lib/PictureNote.svelte:37`.
- "Today" and "Yesterday" are worked out two ways (`lib/chat-list.ts:11-14`,
  `lib/files-list.ts:14-26`).
- Decimal GB beside binary sizes in `lib/runpod-rental.ts:32, 41`.
- Dead: `projectOf` (`lib/projects.svelte.ts:72`) and `storedImage` (`lib/stored-image.ts:5`).
  About 45 symbols are exported but used only in their own file.
- A doc comment with nothing under it, and stale mentions of `store.rs`, in
  `lib/skills.svelte.ts:34, 154, 166`.
- Two ways to make an id: `lib/prompts.svelte.ts:45, 61` against `randomUUID` elsewhere.
- `storeRequest` and the PNG writer are in both `web/scripts/seed.ts:5-61` and `e2e/helpers.ts`.

**Done on `long-tail`**, but for two things. The time of day, and which day it is, are told in
`lib/dates.ts` (`dca73ceb`); the two dead functions, a dozen exports and the stale comments are gone
(`2f194367`); an id is made one way (`ed0ef6b4`); and the PNG writer and the requests to the store
from outside the page are written once for the scripts and the tests (`10865735`). RunPod's decimal
GB stays, as changing it changes the numbers a user sees: that is Mikael's to say. Types used only
in their own file stay exported where an exported function names them.

## U. Components, views and styling

### U1. Escape is a convention every overlay re-implements, and five menus don't

Brittleness · high · S–M, piecemeal · confirmed by reading, and re-read; not tried in a browser

- `views/Chat.svelte:213-221` stops the streaming reply on any Escape that isn't
  `defaultPrevented`. Its comment says each menu "marks its Escape as handled".
- `lib/click-elsewhere.ts:7-21`, the only shared helper for dismissing, handles clicks only.
- No key handling at all in `lib/ExportMenu.svelte:30-42`, `lib/WorkViewMenu.svelte:12-23`,
  `lib/Composer.svelte:272-282`, `lib/TopBar.svelte:191-204` with `lib/ModelMenu.svelte`, or
  `views/Chat.svelte:242-252`. With one of these open during a reply, Escape stops the reply and
  leaves the menu open.
- Suspected: `lib/DeleteMessage.svelte:18-20` closes its question on Escape without marking it,
  so it would stop a reply too.
- The overlays that do handle it use three mechanisms:
  - `preventDefault` on capture: `web/src/App.svelte:113-118`, `lib/Sheet.svelte:42-49`,
    `lib/SettingsDrawer.svelte:28-34`, `lib/PromptPicker.svelte:24-30`,
    `lib/MapStep.svelte:161-167`;
  - `stopPropagation` only: `lib/ChatRow.svelte:159-162`, `lib/ProjectRow.svelte:179-182`,
    `lib/ProjectNameField.svelte:38-41`, `lib/RowMenu.svelte:88-90`,
    `lib/QuickOpen.svelte:119-122`, `lib/ChatSwitcher.svelte:74-77`;
  - `preventDefault` on the element: `lib/ConversationTitle.svelte:37-41`,
    `lib/FindBar.svelte:246-249`, `lib/MessageEditor.svelte:64-68`, `lib/Lightbox.svelte:56-62`.
- `lib/Sheet.svelte:15-21, 42-49` and `lib/SettingsDrawer.svelte:18-24, 28-34` are the same
  taking and giving back of focus, and Escape-unless-`dialog[open]`, twice.

**Why it matters.** A user loses a reply by closing a menu. The overlays that only
`stopPropagation` work only because Chat listens on the window as the event bubbles.

**Change.** Grow `click-elsewhere.ts` into a `dismissable` action (a click outside, Escape with
`preventDefault`, and optionally giving focus back), and a small `Popover.svelte` for the trio of
`.popwrap`, `.pop` and `open`. The five menus first, then `Sheet` and `SettingsDrawer`. One
browser test: "Escape with a menu open doesn't stop the reply".

**Fixed on `review-fixes`.** `lib/dismissable.ts` closes a menu on a click elsewhere or on Escape,
and takes the key only while the menu is open. The five menus use it, and
`lib/DeleteMessage.svelte` marks its Escape as handled (`e2e/escape.spec.ts`). Still standing:
there is no `Popover.svelte`, focus isn't given back to the button, and `Sheet` and
`SettingsDrawer` are as they were.

### U2. The settings "limit" number field is hand-written about 25 times

Duplication · medium · S–M, a card at a time · confirmed

- The same 12-line block (a `.field`, a label, `<small>up to …</small>`, and a number input whose
  `onchange` does `within(...)` and writes the value back) is at
  `lib/SandboxCard.svelte:105, 120, 135, 150, 165, 180, 195, 212, 236, 251, 266, 309, 328, 343`.
- And at `lib/WebSearchCard.svelte:172, 189, 239`, `lib/AppsCard.svelte:143, 158`,
  `lib/ComfyCard.svelte:72, 131`, `lib/GeneralCard.svelte:12, 17`.
- Three cards each made the abstraction for themselves: `lib/DocumentsCard.svelte:17-29, 55-67`
  and `lib/MemoriesCard.svelte` (about 101-105 and 203-215) each define a
  `{#snippet limit(...)}` and a `set()`; `lib/RunPodLimits.svelte:12-57, 65-85` uses a table and
  a loop, with a different check (`Number.isInteger(n) && n > 0`, and no upper bound).
- Other ways to parse: `parseInt` in `lib/FlmServeCard.svelte:85`,
  `lib/LlamaServeCard.svelte:114`, `lib/RemoteApiCard.svelte:114`, `lib/ModelCard.svelte:63`;
  `number()` and `decimal()` in `lib/KokoroServeCard.svelte:48-56`; `saveNumber` in
  `lib/RunPodCard.svelte:51-55`.
- `codeViews` can be edited from two cards: `lib/SandboxCard.svelte:195` and
  `lib/WebSearchCard.svelte:189`.

**Why it matters.** With the rule that every limit is a setting, this block is the piece of the
page added most often, and each copy can clamp, label or revert differently.

**Change.** One `LimitField.svelte` taking `{id, label, key, bounds, unit}`, lifted from
`DocumentsCard`'s snippet. With P2, its bounds come from the server.

**Fixed on `settings-table`.** `lib/LimitField.svelte` draws a limit of the page's settings, with
its bounds from the server's table, on the seven cards that have them; the two cards' own snippets
are gone.

**Fixed on `shared-components`.** The numbers of the config file have one field too,
`lib/NumberField.svelte`, which `LimitField` is a use of, and what is typed is read in one place,
`lib/numbers.ts`, with a named reader for each kind of number. Two differences between the cards
are kept, as a user can see them: RunPod's fields go back to the saved number when one is refused
and the runners' keep what was typed (`after`), and a fraction is refused by RunPod's and cut by the
runners'. The page still has its own copy of these numbers' bounds, passed in where a card had one.

### U3. Turn steps: one line shape written about 14 times, and step shells copied between components

Duplication and factoring · medium · M, piecemeal · confirmed

- `lib/TurnStep.svelte:80-345` is a chain of 14 `{#if step.kind}` branches.
- The ternary of verbs for run, err, stopped and ok repeats at `lib/TurnStep.svelte:95-101,
  124-130, 176-182, 185-191, 235-241`.
- The `<small>` block of state (the dots, `step.err`, "stopped by you", the detail) repeats at
  `lib/TurnStep.svelte:105-109, 146-149, 160-163, 196-199, 245-249, 338-342`.
- The `.wstep` CSS block is copied word for word in `lib/TurnStep.svelte:353-399`,
  `lib/AssistantMessage.svelte:379-406` and `lib/memories/MemoryLine.svelte:66-103`.
- `lib/RunStep.svelte:78-167` and `lib/InstallStep.svelte:88-164` share about 60 identical lines
  of CSS; `lib/ImageStep.svelte:243-257` repeats the pattern.
- The rule "details with a turning chevron, and an override for reduced motion" is declared again
  in `lib/InstallStep.svelte:128-140`, `lib/RunStep.svelte:133-145`,
  `lib/ImageStep.svelte:248-257`, `lib/WorkThought.svelte:62-70`, `lib/Reasoning.svelte:71-79`,
  `lib/AssistantMessage.svelte:430-441` and `lib/WorkPanel.svelte:253-262`.
- The summary "Worked for X · N steps · N failed" is written twice: `lib/WorkPanel.svelte` at
  about 109-118 and `lib/AssistantMessage.svelte:286-295`.
- A phase's wording lives in three tables: `lib/turn-work.ts:140-173`, a `switch` with a
  `default:`, so that a new phase silently reads "Reading the prompt"; `lib/TopBar.svelte:45-64`;
  and `lib/monitor/Overview.svelte:52-79`.

**Why it matters.** Each new tool adds a branch by copying a neighbour, and a fix to the wording
or to a state has to be made in five or six places.

**Change.** A `StepLine.svelte` (icon, verb, subject, state), a `stepVerb(step, {run, ok, err})`
in `turn-work.ts`, and one `Disclosure` shell for Run, Install and Image. Keep the class names
`.wstep`, `.run` and `.img`: the browser tests select them 23, 11 and 6 times.

**Fixed on `shared-components`.** A step that is a line is one use of `lib/StepLine.svelte`, which
says for all of them that a step goes on, why it failed and that the user stopped it; a step that
opens is one use of `lib/StepDetails.svelte`. Their verbs go through `stepVerb`, which wants one for
each way a step can go. The turning chevron is the class `folds` in `styles/controls.css`, and the
work in a line is `lib/WorkSummary.svelte`, counted by `workCounts`. A phase's words for the reply,
the top bar and the Monitor are one table, `lib/turn-phases.ts`, where a phase left out is a type
error. `TurnStep` still has a branch for each kind of step, now only with what is its own: its icon,
its words and what it came to. A run keeps its two verbs, as how it ended is said beside them, and
the map's row in the panel keeps its own markup.

### U4. No shared dialog or confirm: 13 dialogs style themselves

Duplication · medium · M, a dialog at a time · confirmed

- `<dialog class="card …">` at `lib/DeleteProject.svelte:76`, `lib/ForkDialog.svelte:58`,
  `lib/AddLlamaModel.svelte:133`, `lib/LlamaModels.svelte:325`, `lib/BinDialog.svelte:33`,
  `lib/Lightbox.svelte:115`, and at `views/Skills.svelte:294`, `views/Prompts.svelte:154`,
  `views/Files.svelte:303`, `views/Documents.svelte:520, 546, 555`, `views/Models.svelte:284`.
- `::backdrop { background: #0008 }` is written seven times: `lib/DeleteProject.svelte:154`,
  `lib/ForkDialog.svelte:113`, `lib/LlamaModels.svelte:407`, `lib/AddLlamaModel.svelte:302`,
  `lib/BinDialog.svelte:103`, `views/Models.svelte:451`, `styles/library.css:217`.
- The trio of `askDelete`, `pending` and `remove` repeats in `views/Prompts.svelte:56-66`,
  `views/Skills.svelte:101-112`, `views/Files.svelte:133-149`, `views/Models.svelte:69-88`,
  `views/Documents.svelte:301-312` and `lib/LlamaModels.svelte:88-103`.
- The dialog that removes a model, and its CSS, are nearly word for word in
  `views/Models.svelte:284, 445-467` and `lib/LlamaModels.svelte:325-350, 402-415`.
- "No cancelling while busy" is handled in four dialogs (`lib/LlamaModels.svelte:329`,
  `lib/ForkDialog.svelte:62`, `lib/AddLlamaModel.svelte:137`, `views/Models.svelte:288`) and not
  in the others.
- The question asked in place is built twice: `lib/DeleteMessage.svelte:18-39` and
  `lib/ProjectRow.svelte:174-197`.
- There is no `.sbtn--danger`. The danger button is declared again as `.navask__delete`
  (`lib/ProjectRow.svelte:486`), `.project-delete__go` (`lib/DeleteProject.svelte:225`),
  `.remove-button` (`lib/LlamaModels.svelte:413`, `views/Models.svelte:467`), `.ask__delete`
  (`lib/DeleteMessage.svelte:65`), `.bin__go` (`lib/BinDialog.svelte:195`) and
  `.library-row__delete` (`styles/library.css:80`).

**Why it matters.** Every destructive action is a fresh copy of markup, state and CSS.

**Change.** A `Dialog.svelte` (`showModal`, the backdrop, a width, busy blocks cancel, a row of
actions) and a `ConfirmDialog.svelte` (`title, body, confirmLabel, danger, onconfirm`), with
`.sbtn--danger` in `controls.css`.

**Fixed on `shared-components`.** `lib/Dialog.svelte` is the frame of every dialog but the
lightbox, which is the whole window: its width, its backdrop, the heading that names it, and that
nothing cancels it while it is busy. `lib/ConfirmDialog.svelte` on it asks before something is
deleted, removed or let go of: `ask(what)` opens it, and what doing it throws is said in it. The
question asked in place is `lib/AskInPlace.svelte`. The Files dialog, which had a busy state, can't
be cancelled while it deletes either. The danger buttons are in `styles/controls.css`, but still in
three looks, `.sbtn--danger` (red text), `.sbtn--danger-solid` and `.sbtn--danger-hover` (red once
pointed at), as each is something a user sees: which is to win is Mikael's to say. Removing a file
of a skill still asks in its own way (`lib/SkillFiles.svelte`): "Keep" and "Remove", and neither
Escape nor the focus.

### U5. Newer features hold server calls and server state in components

Factoring · medium · M, a feature at a time · confirmed

- API functions are imported straight into components: `lib/TrainingCard.svelte:4`,
  `lib/TrainingFiles.svelte:5`, `lib/TrainingApproval.svelte:4`, `lib/SaveToComfy.svelte:4`,
  `lib/RunPodCard.svelte:4`, `lib/AddLlamaModel.svelte:7`, `lib/AddFromHf.svelte:7`,
  `lib/SkillFiles.svelte:14`, `lib/documents/DocumentFiles.svelte:9`, `lib/ImageStep.svelte:10`,
  `lib/PictureJobs.svelte:8` and `views/Models.svelte:3`.
- Two components write the same field of a store from their own fetch: `runpod.trainings = all`
  at `lib/TrainingCard.svelte:63` and `lib/TrainingFiles.svelte:77`.
- `loraPlaces()` is fetched apart at `lib/RunPodCard.svelte:20-22` and
  `lib/SaveToComfy.svelte:56`.
- `lib/AddLlamaModel.svelte:51-73` rolls its own guard for the latest request.
- The three kinds of approval have three architectures:
  - `lib/documents/ProposalCards.svelte:20-38, 60-82` keeps `views`, `busy` and `problems` by id
    in the component and fetches in an `$effect`. The thread draws only what is near the screen,
    so it fetches again each time it is mounted.
  - `lib/memories/MemoryCards.svelte:10-12` reads a store's cache.
  - `lib/TrainingCard.svelte:55-65` calls the API itself.
- `views/Documents.svelte` has about 350 lines of script that are an editor's state machine,
  while `doc-store.svelte.ts` holds `editing`. It writes `editing.*` itself at
  `views/Documents.svelte:153-155`.
- `views/Documents.svelte:100-107` is an effect used as a mailbox: it reads and nulls
  `documentsView.open` and `.edit`, which `lib/TurnStep.svelte:274-276` and
  `lib/documents/ProposalCards.svelte:85` set.
- Turning an error into text differs by file: `views/Documents.svelte:109`,
  `views/Skills.svelte:63` (which answers `''` for what isn't an `Error`),
  `lib/documents/ProposalCards.svelte:28`, and inline in `lib/AddLlamaModel.svelte:69, 128` and
  `lib/AddFromHf.svelte:74`.

**Why it matters.** These flows can't be tested without a DOM, behave differently when mounted
again, and can race on the shared field.

**Change.** Move the calls for trainings, proposals and LoRA places into their stores, behind
one `run(action)` helper that owns busy and problem. Move the Documents editor's actions into
`doc-store.svelte.ts`. `reason(e)` in `util.ts` (P10's `errorMessage`).

Checked and fine: 19 components read `store.cur` themselves and 3 take `conv` as a prop
(`lib/ContextMeter.svelte:9`, `lib/ExportMenu.svelte:9`, `lib/ChatSheet.svelte:20`). It is mixed,
but there are no chains of props handed down.

**Touched on `long-tail`.** An error is turned into text by `errorMessage` (`73f231dd`), but where
nothing is said of what isn't an `Error`, as in `views/Skills.svelte`. The calls still made in the
components are for the round on them.

### U6. Parents restyle children's internals through `:global`

Brittleness, with residue · medium · M, piecemeal · confirmed · re-read (the stripped frames)

- `views/Models.svelte:370-516` has 24 `:global` rules on `.model-row`, `.model-identity`,
  `.model-actions`, `.model-storage` and `.pull-result--row`. That markup lives in
  `lib/LlamaModels.svelte:143, 219, 298`. The row is written four times in all, the fourth at
  `views/Models.svelte:195`.
- `lib/TopBar.svelte:254-447` reaches into `ConversationTitle` (`.top__title`, `.title-button`,
  `.rename`), `PromptPicker` (`.prompt-picker`, `.chip`) and `ModelMenu` (`.menu--top`).
- `lib/TopBar.svelte:384-411` shows and hides chips by `.app[data-chat]` and `[data-view]`, with
  an `!important` at line 395.
- `lib/WorkPanel.svelte:319-327` sets `border: 0; background: none` on `.run`, `.install` and
  `.img`. Those frames in `RunStep`, `InstallStep` and `ImageStep` are therefore never seen: the
  only chain is `WorkPanel`, `TurnStep`, the step.
- `lib/SettingsDrawer.svelte:130-138` strips every settings card's `.card` frame and hides its
  `.h2`.
- `views/Chat.svelte:362-382` restyles `.picker__btn` and `.menu`.
- `web/src/App.svelte` at about 228-252 places `.rail`, `.nav` and `.artifact-panel`, which
  `Rail`, `Sidebar` and `PreviewPanel` own.

**Why it matters.** Renaming a class inside the child compiles cleanly and breaks the parent's
layout, with nothing to say so. The stripped frames are dead CSS that still has to be kept in
step.

**Change.** Give the child a variant prop (`bare`, `compact`) or CSS custom properties. Take out
a `ModelRow.svelte` with its own CSS. Delete the frames that are always stripped.

### U7. Cross-component contracts held by DOM strings

Brittleness · medium · S, piecemeal · confirmed

- `'.composer textarea'` is queried from `web/src/App.svelte:77`, `lib/QuickOpen.svelte:95` and
  `lib/ReplySuggestions.svelte:12`.
- `'msg-' + id` is made in `lib/AssistantMessage.svelte:125`, `lib/UserMessage.svelte:45`,
  `lib/PictureNote.svelte:46` and `lib/TrainingNote.svelte:42`, and read in
  `views/Chat.svelte:114, 189, 190`, `lib/FindBar.svelte:116, 135, 203`,
  `lib/ChatFiles.svelte:77, 85`, `lib/thread-window.svelte.ts:135-151` and
  `lib/files-rail.svelte.ts:41`.
- `views/Chat.svelte:115, 190, 197` also assume that the reply's parent is `.reply`, and that its
  grandparent's `padding-bottom` is the thread's.
- `.stage` is queried from `lib/ChatFiles.svelte:82`, and `step-{reply}-{at}` joins
  `lib/ImageStep.svelte:90` to `lib/reveal.ts:26`.

**Why it matters.** A new kind of item in the thread has to know to set the id, or find, scrolling
to it and the files rail silently skip it; `PictureNote` and `TrainingNote` were both added this
way. A change of wrapper in the thread breaks pinning without an error.

**Change.** One module with `messageDomId(id)` and `messageElement(id)`, and a `focusComposer()`
that `Composer` registers, used by those that make the ids and those that read them.

### U8. Approval cards and notes under a reply are three parallel copies

Duplication · medium · S–M, piecemeal · confirmed

- `lib/documents/ProposalCard.svelte`, `lib/memories/MemoryCard.svelte` and
  `lib/TrainingCard.svelte` share one shell's CSS under three names (`.proposal`, `.memory`,
  `.training`): the grid, `padding: 10px 12px`, a 1px line border, an 8px radius,
  `.is-pending` and `.is-waiting` with `border-color: var(--accent)`, `__head`, and
  `.badge { margin-left: auto }`. Each has its own `STATES` map with "Waiting for you" in it.
- `lib/PictureNote.svelte` and `lib/TrainingNote.svelte` share the note's shell and an identical
  `goTo()` (`lib/PictureNote.svelte:41-43`, `lib/TrainingNote.svelte:37-39`), with about 35
  identical lines of CSS.

**Why it matters.** A fourth kind of approval is likely and would be a fourth copy. What
approving and refusing do while busy or after a failure already differs by kind (U5).

**Change.** An `ApprovalCard.svelte` (head, state badge, a body snippet, an actions snippet, the
problem) and a `ThreadNote.svelte`.

**Fixed on `shared-components`.** What waits for the user is drawn by `lib/ApprovalCard.svelte`:
the frame, the head with where it stands, the row of buttons and why the last one didn't work. A note
under a reply is drawn by `lib/ThreadNote.svelte`, with its line, its link up and its reasons. The
proposal's, memory's and training's cards and the two notes keep what is their own: their words, what
there is to see, and the calls they make, which are still made in the components (U5).

### U9. The three serve cards are drifted copies, and On/Off is done three ways

Duplication · medium · S–M, piecemeal · confirmed

- The same head (status, restart, note, `serve-error`, the log line, `serve-problem`) in
  `lib/LlamaServeCard.svelte:30-53`, `lib/KokoroServeCard.svelte:59-83` and
  `lib/FlmServeCard.svelte:29-50`.
- The same derivation of `owned` at `lib/LlamaServeCard.svelte:15`,
  `lib/KokoroServeCard.svelte:18` and `lib/FlmServeCard.svelte:11`.
- The same "Start with Nektar" segment at `lib/LlamaServeCard.svelte:56-70`,
  `lib/KokoroServeCard.svelte:86-100` and `lib/FlmServeCard.svelte:52-58`.
- The same read-only field, "Command … set in the config file", at
  `lib/LlamaServeCard.svelte:71-90` and `lib/KokoroServeCard.svelte:101-121`.
- A setting that is yes or no is a `Switch` in `SandboxCard`, `WebSearchCard` and `RunPodCard`; a
  `.seg` pair of On and Off in `ComfyCard`, the serve cards, `ModelCard` and `ServerSetting`; and
  a `.seg` in the order Off, On in `lib/MemoriesCard.svelte` (about 112-117 and 190-195).
- `saveKey` is word for word in `lib/RemoteApiCard.svelte:13-17` and
  `lib/RunPodCard.svelte:44-48`.

**Why it matters.** A fourth runner means a fourth copy, and the same kind of setting looks
different from card to card. E6 is the server's side of this.

**Change.** A `ServeHead.svelte` and a `StartWithNektar.svelte`, or one `ServeCard` shell with a
body snippet; pick one control for yes or no.

**Partly done on `shared-components`.** `lib/ServeCard.svelte` is the card of a server Nektar runs,
with its head; `lib/StartWithNektar.svelte`, `lib/CommandField.svelte` and `lib/KeyField.svelte` are
the fields they had copies of, and `owns` in `lib/runners.ts` says whether the server is Nektar's to
start again. The yes-or-no settings still have the control each had, as which one it is to be is
Mikael's to say. Also kept, as they differ on purpose or as a user would notice: `flm serve`'s "Start
with Nektar" can be pressed while a save is under way, and its log is named only once it failed; the
remote API's key can be forgotten without a config file to save in, and RunPod's can't.

### U10. Inline rename is built four times with different blur behaviour

Duplication · low · S · confirmed

- `lib/ChatRow.svelte:137-166`, `lib/ProjectRow.svelte:163-217`, `lib/ProjectNameField.svelte`
  and `lib/ConversationTitle.svelte`. Leaving the field saves in `lib/ChatRow.svelte:164` and
  `lib/ProjectRow.svelte:215`, and discards in `lib/ConversationTitle.svelte:36`, which its
  header comment at line 3 says is meant.

**Why it matters.** The same gesture keeps the typed name in the sidebar and throws it away in
the top bar. Each copy also has its own handling of Escape (U1).

**Change.** One `InlineEdit.svelte` (`value, onsave, oncancel, blur: 'save' | 'cancel'`).

**Fixed on `shared-components`.** `lib/InlineEdit.svelte` is the field of all four. What leaving it
does is a property, `blur`: the sidebar saves and the top bar lets go of what was typed, as each did
and as the top bar's was meant to.

### U11. The active-row listbox is built three times; two scoped classes reuse global names

Duplication · low · S · the listbox confirmed; the effect of `.card` is suspected

- The same markup of an option's row, and the same `scrollIntoView({ block: 'nearest' })`
  effect, in `lib/Picker.svelte:40-42, 54-67`, `lib/QuickOpen.svelte:54-56, 177-195` and
  `lib/ChatSwitcher.svelte:25-27, 105-117`. `Picker` is general already, with a `row` snippet.
- `lib/Picker.svelte`'s root uses a scoped `.picker` (`position: absolute`), while
  `styles/controls.css:119` defines a global `.picker { position: relative }` for something else.
  It works by specificity alone.
- `lib/FilesGallery.svelte:67` uses `class:card` as a modifier of its own. The global `.card` at
  `styles/page.css:16-21` therefore gives its 20px of padding and its border to tiles that
  aren't pictures, and the scoped `.tile` at `lib/FilesGallery.svelte:148-154` overrides
  neither. Whether that look is meant was not verified.

**Change.** Build `QuickOpen` and `ChatSwitcher` on `Picker`, or take the list out as an
`OptionList.svelte`. Rename the two classes that collide.

### U12. Variants of global controls are re-declared locally; the stacking order is bare numbers

Duplication and brittleness · low · S, piecemeal · confirmed

- `.btn-icon` (36px in `controls.css`) is resized in about 17 places, to six sizes. For example
  28px at `lib/BranchSwitch.svelte:48` and `lib/MapStep.svelte:461`; 32px at
  `lib/FindBar.svelte:337`, `lib/QueuedMessages.svelte:175`, `lib/UserMessage.svelte:121` and
  `lib/AssistantMessage.svelte:606`; 40px at `lib/TopBar.svelte:432` and
  `lib/Sidebar.svelte:469`.
- `.sbtn` is shrunk in eight places. `lib/CodeBlock.svelte:71` even names a scoped `.sbtn--xs`.
- `z-index` values from 40 to 61 are spread over the files, with collisions at 60:
  `lib/Rail.svelte:133`, `lib/RowMenu.svelte:194`, `lib/Sheet.svelte:79, 87`,
  `lib/MapStep.svelte:509, 525`, `lib/ChatSwitcher.svelte:132`, `lib/QuickOpen.svelte:211, 216`,
  `lib/Sidebar.svelte:434`, `lib/charts/Tooltip.svelte:32` and `web/src/App.svelte:230`.
- The header's height, 60px, is a literal in `lib/TopBar.svelte:237`, `lib/Sidebar.svelte:265`,
  `lib/FilesRail.svelte:40` and `lib/PreviewPanel.svelte:75`.
- `.problem` is declared four times (`lib/SandboxCard.svelte:368`, `lib/RaiseCap.svelte:69`,
  `lib/TrainingFiles.svelte:212`, `lib/memories/MemoryLine.svelte:117`) beside the global
  `.serve-problem`. `.linklike` is declared three times (`lib/DocumentsCard.svelte:71`,
  `lib/PodBox.svelte:71`, `lib/documents/ProposalCard.svelte:208`).

**Why it matters.** The next overlay has to guess a `z-index`, and changing the header's height
takes four edits.

**Change.** `.btn-icon--sm` and `--lg`, `.sbtn--xs`, `.linklike` and `.problem` in
`controls.css`; `--z-*` and `--bar-h` in `tokens.css`.

### U13. A settings card is registered in three places and its title is written three times

Residue and factoring · low · S · confirmed

- `lib/settings-sections.ts` holds the id, the title and the health.
- `views/Settings.svelte:149-179` is a chain of ifs from id to component, and
  `views/Settings.svelte:65-79` makes twelve `load*()` calls.
- Each card draws its own `<h2 class="h2">`, for example `lib/SandboxCard.svelte:48` and
  `lib/GeneralCard.svelte:24`. `lib/SettingsDrawer.svelte:136` hides it and shows the registry's
  title at line 42.

**Why it matters.** Adding a card is three edits, and the hidden heading can disagree with the
one shown.

**Change.** Put `component` and `load` in the table of sections, draw with
`<section.component />`, and drop each card's `h2` and `.card` wrapper. Keep the ids: the browser
tests use `#advanced-tools`, `#web-search`, `#comfyui` and `#llama-serve`.

### U14. Small helpers are repeated instead of living in `util.ts`

Duplication · low · S, piecemeal · confirmed

- `plural` is word for word in `lib/FilesList.svelte:47` and `views/Files.svelte:156`. Strings
  with `=== 1 ? …` are in `lib/BinDialog.svelte:17-18`, `lib/DeleteProject.svelte:30, 33`,
  `lib/ProjectRow.svelte:73`, `lib/Sidebar.svelte:73` and `lib/UserMessage.svelte:50`.
- A ticking `now` (a `$state` and a `setInterval` in an effect) is written six times:
  `lib/TopBar.svelte:86-91`, `lib/ImageStep.svelte:44-50`, `lib/PictureJobs.svelte:13-18`,
  `lib/WorkPanel.svelte:73-78`, `lib/DiskUseCard.svelte:17-20` and
  `lib/monitor/Overview.svelte:98-101`.
- The time of day is formatted in `lib/ChatFiles.svelte:41`, `lib/FilesList.svelte:45` and
  `lib/PictureNote.svelte:37` (P15).
- `lib/Composer.svelte`'s `send()` (121-136) and `queue()` (143-159) share their opening.
- Copying to the clipboard is written twice: `lib/CopyButton.svelte:10-12` and
  `lib/CodeBlock.svelte:50-52`.
- The locale for numbers is mixed: the browser's through `nf`, but `'en-US'` in
  `lib/TrainingFiles.svelte:63`.

**Change.** `plural()`, `reason()` and `timeOfDay()` in `util.ts`, and one shared `now` clock
store.

**Partly done on `long-tail`.** The time of day (`dca73ceb`) and the error in words (`73f231dd`) are
each written once. The rest stands.

### U15. Residue

Residue · low · confirmed

- A dead branch: `lib/TurnStep.svelte:114-115`, and its import at line 15, can't be reached. Its
  only caller, `lib/WorkPanel.svelte:149-162`, draws `map` steps itself.
- Dead classes: `lib/ProjectRow.svelte:187` carries `navsession navsession--ask`. `.navsession`
  is scoped to `ChatRow`, and `navsession--ask` has no rule anywhere, yet the element matches the
  browser tests' `.navsession` locators.
- A prop nobody uses: `lib/AddLlamaModel.svelte:12` declares `onadded`; its only caller passes
  `() => {}` at `lib/LlamaModels.svelte:323`.
- An attribute nobody reads: `web/src/App.svelte:138` sets a constant `data-mode="text"`, found
  nowhere else in `src` or `e2e`.
- Classes that exist only for the tests, with no CSS rule and nothing marking them: `used-skill`
  (`lib/AssistantMessage.svelte:133`, 7 uses), `ctxcard` (`lib/monitor/ContextCard.svelte:120`),
  `tlabel` (`lib/Reasoning.svelte:36`), `gpu-too-small` (`lib/LlamaModels.svelte:272, 281`) and
  `dropped` (`lib/InstallStep.svelte:69`).

**Why it matters.** The browser tests select about 178 class names in all, and `src` has only
two `data-testid`s. Any tidying of CSS from the findings above has to search `e2e/` first, and
nothing says so.

**Change.** Delete the dead items. When a refactor touches a class the tests select, move the
test to a role or a `data-testid`.

## In good shape

Leave these alone.

- **The store's schema** (`src/store/schema.rs`): versioned migrations in one immediate
  transaction, a backup first, a newer schema refused, and tests.
- **The store's errors.** Its `Error` enum, with the `write`, `result`, `saved` and `failure`
  helpers in `src/store_routes.rs`, keeps about 60 handlers thin; `change_in_order` puts the
  writes to one path in order. Replies written by the turn and by background picture jobs at
  once go through `save_reply_merged` and `update_reply`, in immediate transactions.
- **A turn's control** is typed from end to end (`Stopped`, `Signal`, `Stop::or_steered`,
  `Broken`, in `src/turns/answer.rs`). `watch_turn` and `failed`
  (`src/turns/mod.rs:995-1045`) catch a turn's task that panics and save the reply as failed.
- **RunPod's watcher** (`src/runpod/watch.rs`, `src/runpod/tell.rs`). Its state is in the store,
  a step at a time. A pod is written down before it is asked for and found again by name. RunPod
  holds a lease that stops the pod without Nektar. Notes are idempotent by key. A restart in the
  middle of a step is safe by construction.
- **`Supervisor`** (`src/supervisor.rs`): one abstraction used three times, with a process
  group, the parent-death signal, a staged watch channel and a failure that carries the log's
  tail.
- **Telemetry**: the SDK's crates, bounded queues that drop and count, every cap a `Bounded`
  setting.
- **The sandbox's periphery** takes narrow parameters and not `&App`, and keeps its state on
  disk only. The manifests use real YAML and TOML parsers and fail closed. `Upstream` is shared
  by FLM, llama-server and the remote API. The Hugging Face download resumes and checks
  checksums.
- **The page's HTTP path** (`lib/http.ts`): every request goes through `request`, with the
  page's header and a typed refusal. The other two `fetch` calls are a blob URL and the map's
  style.
- **The page's write queue** (`lib/store-writes.svelte.ts`): writes to one entry in order, with
  retry, replace and flushing on leaving, and it is tested.
- **The live turn on the page** (`lib/chat.svelte.ts:317-364, 536-559`): the server is the
  source of truth, and the page mirrors events and reconciles at start, at end and after a
  reload. A dropped stream, a reload mid-turn and a phone waking are all handled.
- **Effects, timers and listeners** in components: effects are commented and give back their
  clean-up, the uses of `untrack` are deliberate, and listeners on the window go through
  `<svelte:window>` or actions. `lib/drafts.svelte.ts` and `watchSettings` use `$effect.root`
  soundly.
- **Phone, desktop and app**: one mechanism throughout (`viewport.narrow`, nine
  `@media (max-width: 700px)`, `inApp`).
- **The large chat components** (`AssistantMessage`, `Composer`, `TopBar`, `Sidebar`,
  `views/Chat`) have modest scripts, with their logic in `turn-work.ts` and the stores, and
  narrow lists of props. `FilesList` and `FilesGallery` share one contract of seven props.
- **Inventory**: every component is imported somewhere, every global CSS class has a user, and
  dead code is slight. `RowMenu`, `Sheet`, `Lightbox`, `longPress`, `listDrag` and `library.css`
  are real primitives, reused.
- **Tests are isolated** (their own temporary folder, port 0, stand-in runners) and named for
  behaviour; the unit tests that exist test behaviour and not implementation.

## Found while fixing

Defects that turned up while the findings above were being fixed, and were left alone because
they were outside the change at hand. None is fixed unless it says so.

- **A limit's error lands under another field.** `save` in `web/src/lib/RunPodLimits.svelte:49-55`
  waits for the save and then takes whatever is in the shared `runpod.error`. When another field of
  the card is refused meanwhile, its error is shown under "Limits" and stays there. It makes
  `e2e/runpod.spec.ts:97` fail now and then: 11 of 60 runs when repeated side by side, by the agent
  that built `typed-reads`, which didn't measure how often it failed before. Read, and the
  mechanism confirmed in the code; the count is the agent's.
  **Fixed on `shared-components`**: a save answers why it was refused, so the limits show their own.
- **A stopped search for pictures stays "running".** `search` runs both kinds of search, and
  `stopping` in `src/turns/tools/searching.rs` marks the step of a call the user stopped only when
  it is a search of the web's pages (`WebKind::Search`). Read in the code, not run.
  **Fixed on `long-tail`** (`b275d614`).
- **Deleting a file leaves a training's sample pictures on its step.** `forget` in
  `src/store/files.rs` takes a deleted picture off the `pictures` of an image step, and a training
  step keeps its own under `samples`. Read in the code, not run.
  **Fixed on `long-tail`** (`d83d35ac`).

Found while the tools were given their shape (`tool-shape`). The first six were read in the code
by the review after the agent reported them, and none was run:

- **A page that goes away while its turn starts may leave Nektar busy.** `start` in
  `src/turns/mod.rs` takes the runner (`Turns::begin`) and then waits for the save and for what the
  reply is written from (`start_reply` in `src/turns/begin.rs`: the model's facts, the memories,
  the sandbox) before the turn's task is started. A handler whose page has gone is dropped where it
  waits, and nothing frees the runner then, so no turn could begin until the server is restarted.
  Starting the turn in a task of its own, which the handler waits for, would close it.
  **Fixed on `long-tail`** (`28eb457a`) in that way.
- **A reply stays "being written" when its turn can't be read.** `Begun::save` in
  `src/turns/mod.rs` saves the question and the empty reply, and then reads the prompt, the
  settings and the skills. When that read fails the runner is freed and the two messages stay, the
  reply as running until the server next starts. The same holds for a queued message and for a
  note; a training's note is tried again, and can then go in twice.
  **Fixed on `long-tail`** (`28eb457a`): it is read before anything is saved.
- **A store failure loses a training's note.** `put_in_chat` in `src/turns/notes.rs` takes any
  failure to find the note's place for the chat being gone (`let Ok(Some(end)) = end else`), and
  answers `Posted::Nowhere`, on which the note counts as posted (`notes.rs:208`).
  **Fixed on `long-tail`** (`a0446f6f`): a failure is no longer taken for the chat being gone.
- **A picture's note isn't tried again.** `src/turns/jobs.rs:310` ends the job on `Posted::Failed`
  as on `Posted::Nowhere`, where a training's note is kept and tried later (`notes.rs:207`).
  **Fixed on `long-tail`** (`a0446f6f`).
- **`open` tells the model two lengths that are settings.** Its description says a page is cut to
  "a few thousand characters" and a text file to "about 12,000" (`open_tool` in
  `src/turns/tools/searching.rs`), whatever "webPageChars" and "webTextChars" are set to. Putting
  the numbers in changes what the model is sent, so it was left.
  **Fixed on `long-tail`** (`b275d614`): the model is told the lengths Settings has.
- **A map with no places uses up a map.** `Maps::call` in `src/turns/tools/maps.rs` counts the map
  before `show_map` finds that the call names no place, and the call leaves no step.
  **Fixed on `long-tail`** (`b275d614`).
- **How tools take what they are given differs from tool to tool.** By the agent's reading, and
  held as it is by `tests/server/odd_arguments.txt`: `run` doesn't trim its language's name or fold
  its case, and refuses `py`; a search whose `kind` is "Images" or " images" searches pages;
  `folder: ""` in `save_lora` means the folder from Settings; `train_loras` takes a stray
  top-level `name` into its step; and a number written as text is taken by `search` (its page and
  count) and by a map's `lat` and `lon`, and by no other field. Each is now one word on a field in
  the tool's struct of arguments.
  **Partly fixed on `long-tail`** (`41ecc7e2`, point 8 below): every numeric field takes a number
  written as text. The other differences stand.
- **Four tools answer though they aren't offered.** `generate_image`, `view_image`, `save_lora`
  and `propose_document` each say why they can't do what was asked, where any other tool that isn't
  offered is answered "There is no tool named" (`answers_unoffered` in each family). Meant, by
  their comments; whether "no such tool" would serve a model better is open.
  **Settled on `long-tail`** (`16a601a1`, point 9 below): `generate_image` is "There is no tool
  named generate_image." when it isn't offered. The other three stay.

Found while the page's shared components were built (`shared-components`). Each was read in the
code by the review after the agent reported it. The agent saw the first three on a page; the
others were not run:

- **Two quick saves of a server's settings lose the first.** `saveKokoroServe`
  (`web/src/lib/kokoro-serve.svelte.ts`), `saveLlamaServe` (`llama-serve.svelte.ts`) and
  `saveServe` (`flm-serve.svelte.ts`) each send every setting as the page last knew it, with the
  one that changed. A save sent before the one before it is answered carries that one's old value,
  and whichever is answered last stands; a late success also clears a newer error. The agent saw
  it once in 24 runs of Kokoro's card. It is P1 again, a card at a time.
  **Fixed on `long-tail`** (`94627665`, `c8112821`, `0f1f09cd`; P10).
- **A stopped map reads "Showed a map of 0 places".** `mapShown` in `web/src/lib/WorkPanel.svelte`
  says a stopped map as one that was shown, as the row did before it had a table of verbs.
- **A stopped step says so in three ways.** A picture says nothing (`ending` in
  `ImageStep.svelte`), a run says "stopped" (`RunStep.svelte`), and every step that is a line
  says "stopped by you" (`StepLine.svelte`).
- **Most errors under a card have no colour.** `class="problem"` has no rule in
  `web/src/styles/`. `ApprovalCard.svelte` and `memories/MemoryLine.svelte` colour their own;
  `RaiseCap.svelte` and `TrainingFiles.svelte` set only a margin; and `views/Documents.svelte`
  (three places, the New document dialog among them), `SaveToComfy.svelte`, `PodBox.svelte`,
  `TrainingApproval.svelte` and `documents/ProposalCards.svelte` have no rule at all, so why
  something didn't work is in the colour of the text around it.
- **Jobs in the background aren't followed from a page that has just loaded.** `loadJobs` is
  called from two places only, both in `web/src/lib/chat.svelte.ts`: when a step of a turn makes a
  picture in the background (289), and when a turn the page followed ends (379). A page opened
  while a job runs learns of it at the end of its next turn.
  **Fixed on `long-tail`** (`71bf421f`).
- **A number of Kokoro's left empty stays empty.** The field keeps what was typed
  (`after="typed"` in `NumberField.svelte`), and for an empty field the card saves the number
  there was (`numberOr`, `wholeOr`), which doesn't change, so nothing writes it back into the
  field (`KokoroServeCard.svelte`).
- **A document can be deleted twice.** `remove` in `views/Documents.svelte` says nothing of a
  delete under way, so the dialog's button stays as it is until the server has answered.

Found while the server's shared components were built (`server-components`). The first is in a
kept text file (`src/service_errors.txt`); the others were read in the code and not run, by the
agent, by the review, or by one of two reviewers who compared the refactors with the code before
them:

- **A refused picture is worded as a refused workflow.** "ComfyUI didn't take the picture: ComfyUI
  refused the workflow." `upload` in `src/comfy/client.rs` words an answer that isn't a success
  with `refusal`, which is the job's.
- **Speech asked for while a Kokoro that answers is being restarted is given the old address.**
  `Supervisor::state` says a ready server runs until it has gone, a stop under way included, and
  `KokoroServe::ready` returns its address at once for one that runs.
  **Fixed on `long-tail`** (`ce76b586`): it waits for the one started in its place.
- **A reply that waits for llama.cpp as Nektar starts can miss the start.** `LlamaServe::wait_ready`
  waits for the lock (`Managed::settled`) and then for a start the supervisor knows of. A start at
  launch that hasn't taken the lock yet is neither. `Managed` counts the starts asked for, and
  Kokoro's wait reads the count; llama.cpp's doesn't.
  **Fixed on `long-tail`** (`7b8dc6f9`). The wait for `flm serve` had the same gap, and has the same
  wait now.
- **A Hugging Face download that ends with the server keeps its phase.** `Downloads::close` sets
  its stop flag only, where a download of FastFlowLM's says it is being cancelled.
- **Two installs that fill the download cache together can both be stopped.** Each counts the
  other's folder as in use, which no pruning takes (`Cache::prune` in `src/fetch_cache.rs`,
  `cache_room` in `src/fetch.rs`), so each finds no room. Before, each deleted what the other was
  writing to. Whether one of them should wait is Mikael's to say.
- **An install that can't start may hold a worker of the runtime for a moment.** Its use of the
  cache (`InUse`) is dropped where `install` returns the error (`src/fetch.rs`, after
  `making_room`), and the drop waits for the cache's lock, which a pruning holds while it removes
  folders.
  **Fixed on `long-tail`** (`c360ed6e`).
- **"node, deno or python" is still written by hand** (`src/turns/tools/install.rs:110`), beside
  the table of languages.
  **Fixed on `long-tail`** (`5174eec6`). The model reads the same words.

Differences from the code before that the branch didn't mean to make, each small and left as it
is:

- While the server shuts down, a Hugging Face download that would have been refused for a reason
  of its own (a name that can't be one, no room on the disk) is told "A model download is already
  running." with 409 (`check_free` in `src/downloads.rs`), as the look at the slot comes first.
- When a Hugging Face download and the removal of a FastFlowLM model both begin while `flm pull`
  is being asked for, the refusal names the removal, where it named the download (`begin`).
- A start at launch that fails is logged from `nektar_server::managed`, not from each server's
  module. The text is the same.
- A fork's folders are copied in one task (`fork` in `src/store_routes.rs`). They are all copied
  when the page goes away meanwhile, where those not begun were left out; and a panic in one
  store's copy, or in one's sweep at launch, would skip the stores after it.
- The sweep at launch no longer warns of a half-made folder that has gone by itself
  (`remove_or_say` in `src/chat_folders.rs`).

Two more were put right by the review on the branch: the three cards read why the settings
couldn't be read after the wait for the port, so a file read again meanwhile could show old
settings beside a new error; and what the log says when a fork can't be given a folder was said
outside the request's span.

Limits and waits the branch moved or met, all still constants with the values they had. Which of
them a user can run into, and so should be a setting (one line in `src/page_limits.rs`), is for
the last phase:

- Servers Nektar starts: `kokoro_serve.rs` START_TIMEOUT 120 s; `llama_serve.rs` START_TIMEOUT
  30 s, BUSY_LIMIT 300 s, HELP_TIMEOUT 10 s; `supervisor.rs` STOP_TIMEOUT 10 s, PAGE_TIMEOUT 2 s;
  `runner.rs` FLM_START_TIMEOUT 60 s, LOAD_TIMEOUT 600 s.
- Downloads: `pulls.rs` STOP_TIMEOUT 2 s; `hf/pull.rs` RETRIES 5; `hf/hub.rs` LIST_TIMEOUT 30 s,
  MAX_PAGES 50; `models.rs` MAX_PAYLOAD 4096.
- ComfyUI and speech: `comfy/client.rs` ASK_TIMEOUT 20 s, MAX_LORA_PAGES 50; `comfy/wait.rs`
  MISSES 5; `comfy/room.rs` ASK_TIMEOUT 3 s, FREE_TIMEOUT 10 s, FREED_BYTES 1 GB;
  `speech/mod.rs` PIECE_TIMEOUT 120 s, VOICES_TIMEOUT 10 s.
- RunPod: `runpod/client.rs` TIMEOUT 20 s, CREATE_TIMEOUT 90 s; `runpod/toolkit.rs` TIMEOUT 20 s,
  LONG_TIMEOUT 95 s, UPLOAD_BYTES 8 MB.
- The web: `web/mod.rs` PAGE_TIME 10 s, PAGE_MAX_BYTES 3 MB, and 15 s for a search, written in
  place (909, 1066).
- Code: `repos.rs` TIME_LIMIT 120 s, LIST_TIME 30 s; `fetch.rs` TIME_LIMIT 300 s, REMOVE_WAIT
  30 s, OWN_TIMEOUT_MARGIN 60 s; `manifests/mod.rs` MAX_FILE 16 MB, MAX_MEMBERS 200, MAX_DEPTH 6.

Found while the server's tests were taken off the clock (`tests-off-the-clock`). The first two are
fixed there; the others were read in the code and not run:

- **A chat could be told of its pod twice.** `add` in `src/training/mod.rs` keeps what a chat asks
  for, and only after that does the tool's answer give the pod's address and password and mark the
  note that would say so as not to come (`tell_of_pod`, `src/turns/tools/training.rs`). A look of
  the watcher already under way could store the note in between; the mark then did nothing, and the
  note was posted when the turn ended, and answered.
  **Fixed on `tests-off-the-clock`**: the mark withdraws a note that waits (`told_without_note`),
  and a note is looked at once more before it is posted, with the runner held, as its poster may
  have read the list before the mark (`put_in_chat`, `src/turns/notes.rs`). That second gap was
  read, and never seen.
- **A failed download's message could lose all but eight lines.** `src/pulls.rs` kept the last
  eight reads of what `flm pull` prints, and a command that prints line by line is read so. The
  line that says a file didn't match, which the message goes by, could be among those lost.
  Whether the real `flm` prints that way wasn't looked at.
  **Fixed on `tests-off-the-clock`**: the last 8 KiB are kept, however they were read.
- **A server that is to start with Nektar can be left stopped, with no word why.** `free_port` in
  `src/supervisor.rs` finds a port and lets it go, and the server is started on it only at the end
  of Nektar's own start. When something else answers there by then, `to_start` in `src/managed.rs`
  gives `StartError::Running`, and `launch` logs `Failed` only. The card says that one runs that
  Nektar didn't start for as long as the other is there, and then just that it is stopped. A start
  asked for on the card does say why. `launch` could log the reason and keep it for the card, or
  Nektar could pick another port and try again. Holding the port until the server has it, as the
  tests do, needs a server that binds with `SO_REUSEADDR`: whether the real llama-server does is
  unchecked.
  **Fixed on `long-tail`** (`d6924f38`, point 10 below): it tries one other port, and when that is
  taken too the log and the card say why.
- **A reply stopped right after it asked for a training may not say how to connect.** The note that
  the pod is up is marked as not to come once the tool has answered, before the model has passed
  the answer on (`tell_of_pod`). When the user stops the reply in between, neither tells the chat.
  The pod's card has the address and password all the same.
  **Fixed on `long-tail`** (`9cc98dfc`, point 11 below): the mark is made when the reply ends, and
  only when the reply said the password or ended as the model meant it to.

Found while the browser tests were taken off the clock (`tests-off-the-clock`). The first two were
seen; the third was read in the code and not run:

- **A write to the store can fail when several are made at once.** Each connection waits five
  seconds for its turn (`busy_timeout` in `src/store/mod.rs`), and SQLite keeps no order among those
  that wait. With six writers at once, on a disk busy with other tests, some waited longer: the
  server logged "store: database is locked", and answered 500, "The data store could not complete the
  request." Seen while `files-paging.spec.ts` seeds its chats, when it is run over and over: in 21 of
  80 runs, in 24 of 80 with the spec as it was before the branch, and in 15 of 80 with two of
  Playwright's workers in place of eight. Not seen in a run of the whole suite.
  **Fixed on `long-tail`** (`362b169e`). Two causes were measured, with six writers of a hundred
  rows each: SQLite's waiting writers are in no order and pause ever longer, and the last connection
  to close wrote the log back with the database locked, after nearly every write. The store's
  writers wait in line (`src/store/writing.rs`), and one connection stays open. The longest wait
  went from about a second to 14 ms.
- **The end of a reply hides what went wrong while it was written.** The server's last event has the
  whole reply, and the page takes it over what it has (`applyEvent` in `web/src/lib/chat.svelte.ts`).
  With each piece of a reply made to lose the space before it, all of `chat.spec.ts`,
  `turns.spec.ts` and `queue.spec.ts` passed, as they compare the text once the reply is written.
  Pieces shown twice were caught, by two tests of `turns.spec.ts` that count them while the reply is
  held.
  **Answered on `long-tail`** (`63abb18e`). The page takes the whole reply on purpose, as that mends
  what was lost; `lib/chat.test.ts` now looks at the pieces before the end. That the server sends
  each piece whole is still seen only at the end.
- **A page that comes to the front while its own change is on its way keeps old settings.**
  `reloadSettings` in `web/src/lib/settings-sync.svelte.ts` doesn't read while a write is under way,
  and nothing reads again after it: what another page changed shows only the next time the page
  comes to the front. `settings-sync.spec.ts` failed now and then for it, most likely; it comes back
  until the page reads.
  **Fixed on `long-tail`** (`a1417c17`).

Found while the long tail was done (`long-tail`). Those with a hash are fixed there, or on `main` since; the last ten
are left:

- **What answered on the port picked for llama.cpp's router was taken for it while the router didn't
  run.** With `start = false`, or after a start that failed, `/health` counted it, and its models
  were listed and used. `55f6b743`: with no process of Nektar's running, nothing is sent.
- **Two writes went around the store's line.** Keeping a summary, and moving a chat to another
  project, each made two writes with no transaction around them, so the first was kept when the
  second failed. `85c61efc`: each is one transaction, and the types keep others from it. What only
  reads the store gets `Reads`, which has no way to write, and a helper that writes takes `Writing`.
- **One chat whose note failed held up every other's.** Each round of notes began with the same one.
  `658e9606`: that chat alone is passed over until the next round.
- **A turn that couldn't start never ended its events**, so a page that read them already was told
  every 15 seconds that it is there. `b0232b3d`: they close without an "end", and are a 404 from
  then on.
- **A queued message's reply, or a note's answer, wasn't followed by a page that was busy for longer
  than it looked**, two seconds and five, and showed as empty until the page was loaded again.
  `5bd445ac` (P8). A look at the queue that never returned ended the watch too; it is given up on
  after 30 seconds (`e10a62f0`).
- **A message sent by a Resume or a Send that the server was slow to hear of could go and never be
  shown**, as the queue read meanwhile said it was held. `26f0194e`: what was asked is shown until
  the server has heard of it.
- **A question that couldn't be queued ended the turn the page followed by then.** `10b8308f`: it is
  a branch beside what came meanwhile. The line under the message box says that it wasn't sent and
  why, and its two messages are saved once Nektar has answered in that chat, without the branch to
  show: the server refuses them while the turn runs (`1cac5b2e`).
- **A question refused after another chat was opened was queued in that one**, after its last
  message. Older than the long tail. `f214cdee`: it is queued in its own.
- **A Resume or a Send that the server never answered showed the queue as going for as long as it
  hung.** `d76cf5e1`: after 30 seconds it is let go, the server's word counts again, and the line
  under the box says that it didn't go through.
- **A message queued or let go while a note's turn had the runner waited for some later turn's
  end**, as nothing looked at the queue when that turn was forgotten. `7944f25e`: a turn that comes
  to nothing, or only puts a note in a chat, is given up in one place, which looks at the queue once
  the notes going in are in.
- **A training's note could go into a chat ahead of a picture's that had failed in the same
  round.** `be34b0b8`.
- **A page opened just as Nektar starts read that a server it starts was stopped**, and showed that
  until something read it again: the page follows only one that says it is starting. Older than the
  long tail; two browser tests of llama.cpp's card failed by it now and then. `c4b5ccb0`: one that
  is due to start says so from before the start has begun.
- **The turn's stream was read again every 25 quiet seconds, though the server said it was there**,
  as while a model loads: its comments weren't counted. `58111499`.
- **A download from Hugging Face that took another's place was shown and not followed.** `58111499`.
- **The list of projects could be put back by an older answer that came last**, which folded the
  projects it didn't know. `9cf92640`.
- **The chat list took yesterday to be 24 hours long**, so on the day after the clocks go back a
  chat of yesterday's first hour was under Earlier. `dca73ceb`.
- **A reply whose body isn't JSON at all kept the store from opening**, so Nektar didn't start: a
  statement run at opening (`store/schema.rs`) read every reply's `finish` in SQL, and its error
  ended the opening. Older than this work. `5c757049`, on `main`: such a body is passed over, and the
  log names each message that can't be read. Its chat still doesn't open, with a 500; the list,
  the search and the other chats do, and the chat can be thrown away.
- **A port can still be taken between finding it free and the server binding it.** By decision
  (point 10). The server then ends, and its card says that it ended.
- **The Monitor's poll can show an older answer**, for a second at most (P10).
- **Which of the two ways to take NAT64's prefix is right** for the installs and for the pages is
  open (E9).
- **Two texts on the cards can no longer appear** (below).
- **When the store fails to start a queued message, that message is held and no other is tried**
  (`start_next`), so one queued for another chat in that moment waits for a later turn. By design:
  going on to the next would, in a store that keeps failing, hold every queue.
- **A note that failed is tried again only when a turn ends, a background picture is done, or the
  pods' watcher tells.** In a quiet server without a pod it waits until then. A picture's note is in
  memory and is lost at a restart; a training's is in the store.
- **A page closed while a refused question waits for the turn to end loses that question**: the
  server takes no message into the chat until then.
- **A server's settings sent as the page is left go as one whole**, so one refused field refuses
  those sent with it; and with no status read at that moment, nothing is sent.
- **A read of the queue started during a look discards the look's own read.** A message that left
  the queue in between is then shown by the turn being joined, and missed only when that turn has
  already ended or not begun; it shows when the chat is read again.
- **No test shows another app's run being interrupted**: the stand-in ComfyUI lists a job as pending
  while it reports progress, so `an_app_stops_a_run_it_follows` shows it taken off the queue.

The reviews of the branch put right what it had itself brought: for a time NAT64's prefix was
refused to installs too, which would have stopped them on a network with IPv6 alone (`da18e144`); a
rename, from the list or of the open chat, sent options another page may have changed (`522a236a`,
`b5f8f014`); a save that waited was lost when the page was closed, or when the one before it left no
status (`c8112821`, `0f1f09cd`); a stream with nothing but comments was kept for ever (`e10a62f0`); a
download without a stream was asked for without a pause (`10b8308f`); one reply that couldn't be read
kept every picture under way at the last stop from being marked failed (`8e55f68a`); and a test of a
failing note asked while a note tried again could have the runner (`f09f0bc2`).

Nothing was run against a real ComfyUI, remote API, llama.cpp or Podman, and the desktop app's tests
were not run.

## Decided on 29 December

What the phases left for the owner to say, and what was said. Each was taken as recommended unless
marked. Points 8 to 11 are built on `long-tail`: 8 in `41ecc7e2`, 9 in `16a601a1`, 10 in `d6924f38`
(with `55f6b743`) and 11 in `9cc98dfc`. Points 1 to 7 wait for the round on the components. Points
12 and 13 ask for nothing to be built, and stand.

What a user sees:

1. **A yes-or-no setting is a switch**, on every card.
2. **A delete button has two looks**: filled red where nothing comes back, red text elsewhere. The
   one that is grey until pointed at goes.
3. **A refused number goes back to the saved one**, everywhere, and the error says what was
   refused.
4. **The server sends the bounds of the config file's numbers**, as it does for the page's limits,
   and the page keeps no copy.
5. **The serve cards are alike** in the three ways they differed: whether "Start with Nektar" can
   be pressed while a save is under way, when the log is named, and whether a key can be forgotten
   without a config file.
6. **Settings builds the installer's image** beside the sandbox's, with the same progress. A change
   of its own: it changes what the server sends and the page.
7. **Removing a skill's file asks through the shared dialog.**

What the server does:

8. **A number written as text is taken** by every numeric field of a tool.
9. **`generate_image` that isn't offered is "no such tool"**, as the others.
10. **A port taken before a server uses it**: the card says why and the log too, and Nektar tries
    one other port. The port isn't held until someone has looked at how the real llama-server
    binds.
11. **A reply stopped right after it asked for a training** is told how to connect after all.
12. **No new settings for now** (not as recommended). The constants listed under "Found while
    fixing" stay constants: they haven't been missed.
13. **Left as they are**: a removal of FLM's and a download from Hugging Face don't wait for each
    other; an install that finds the cache full of running installs is stopped; ComfyUI is given
    up on after five misses; the rounds keep their fields in Settings.

## What a user or a client would notice of the long tail

The store:

- One connection to the database stays open, so `nektar.db-wal` stays beside `nektar.db` while
  Nektar runs. A copy of `nektar.db` alone made meanwhile lacks the latest writes, as it could
  before too (`362b169e`).
- `docs/running.md` says how to back up: stop Nektar, then copy the whole data folder,
  `nektar.db-wal` with it when it is there (`77309adf`).

Addresses refused (`28643c9b`, `da18e144`):

- Installs no longer reach the rest of `64:ff9b::/32`, outside `64:ff9b::/96` and `64:ff9b:1::/48`.
- Pages, downloads and the map's services no longer reach `192.88.99.0/24`; `2002::/16` where the
  IPv4 address inside isn't public; `::/96` (`::` and `::1` were refused already); `fec0::/10`; and
  `2001::/32`.
- NAT64's well-known prefix, `64:ff9b::/96`, is as it was for each: installs go by the IPv4 address
  inside, and the others refuse it. Which is right is for the security review.

A server's port:

- When something else answers on the port Nektar picked for llama-server or Kokoro, the server
  starts on one other, and the log says so. When that is taken too the start has failed, and the log
  and the card say why (`d6924f38`).
- A llama-server or a Kokoro that is Nektar's to start is never shown as started elsewhere: with
  something else on its port, its card says that it is stopped. An `flm serve` found at its address
  still is one started elsewhere.
- llama.cpp's models are listed and asked only while Nektar runs its router, where the router is
  Nektar's to start. A request made while it doesn't run fails with the words the Models page has
  (`55f6b743`).
- A reply asked for as Nektar starts waits for llama.cpp or FLM to be up (`7b8dc6f9`), and speech
  asked for during a restart of Kokoro waits for the new one (`ce76b586`).

Tools:

- A number a model writes as text is taken by every numeric field. New are a map's zoom, where
  `read_document` starts, and the steps, prompt and preview of a training's samples and LoRA
  (`41ecc7e2`).
- A call of `generate_image` that isn't offered is answered "There is no tool named generate_image."
  (`16a601a1`).
- A `show_map` that names no place no longer uses up one of the answer's maps, and `open` tells the
  model the lengths Settings has (`b275d614`).
- A chat whose reply was stopped right after it asked for a training is told how to connect to the
  pod by a note (`9cc98dfc`).

The Responses API (`81c41e41`):

- Its replies are on the Monitor and in the profile.
- A remote API that refuses a field, such as `temperature`, is asked again without it, where the
  client got the refusal. A model that refuses `max_tokens` answers without the limit on its answer.

Steps sent one at a time (`8152d892`):

- A page left open from before the update doesn't know a step's event of a turn. Until it is loaded
  again, it shows a reply's steps only once the reply has ended.

The page:

- Settings changed on another page show once this page's own change is saved, and not only the next
  time it comes to the front (`a1417c17`).
- Two quick changes to a server's settings are both kept. They are saved one after the other, and
  what waits is sent as the page is left (`94627665`, `c8112821`).
- A chat renamed from the list keeps its reasoning level as the server has it: the rename no longer
  sends the list's copy (`522a236a`).
- A file dated in the future is under Today, where it was under its date (`dca73ceb`).
- A page that has just loaded follows the pictures being made in the background (`71bf421f`), and a
  job or a download whose connection goes silent is taken up again (`58111499`).

### Left for the round on the components

- Points 1 to 7 of 29 December.
- Two texts that can no longer appear, for a server "external" that Nektar starts: "Something else
  answers on the port Nektar chose for llama-server. Restart Nektar to pick another." in
  `lib/LlamaServeCard.svelte`, and the same of Kokoro in `lib/KokoroServeCard.svelte`.
- What was found on the page and is in its components ("Found while fixing"): a stopped map's words,
  the three ways a stopped step says so, the errors without a colour, Kokoro's number left empty,
  and a document that can be deleted twice.
- The components that call the API themselves (U5, P13).
- Comments that still name `sandbox.rs`, which is a folder now: `deploy/sandbox/Containerfile`
  (two), `deploy/sandbox/nektar-run`, `deploy/sandbox/inventory.py` and `lib/sandbox.svelte.ts`.
- How the stores of Settings' cards differ, kept as it was for points 3 and 5:

| | A save refused | The card while a save is under way | After a save |
|---|---|---|---|
| flm serve | says why; the status isn't read again | not marked busy (`restarting` is a restart's) | nothing more: it applies at the next start |
| llama-server | says why, reads the status again | busy | reads the engine and the models again, also when refused; followed while it starts |
| Kokoro | says why, reads the status again | busy | followed while it starts; the engine isn't read, the voices are once it answers |
| the remote API | says why, reads the status again | busy | reads the engine again, also when refused |
| RunPod | says why on the card, or beside the limits; the status isn't read again | busy | asks RunPod for the account again, also when refused |
| web search | says why, reads the providers again | busy | reads the engine again, also when refused |
| other apps | says why; the list is read again always | busy; the error before it is cleared as the change begins | |

## The 12 December actions

Where each open action of [README.md](README.md) stands. The security actions (S1 to S6) were
not looked at.

| # | Status | Note |
|---|---|---|
| T1 | Open, wider | Steps are typed on write only and `Message::body` is still a map (C2). On the page `Msg` went from 22 to 33 fields and is still written by hand with `Stats` (`lib/convs.svelte.ts:35-63, 110-174`). |
| T2 | Open, worse | `Job::describe` (`src/turns/jobs.rs:172`), `Turn::describe` (`src/turns/mod.rs:317`) and the list of models (`src/routes.rs:276`) are JSON built by hand, and `turns::model_facts` now depends on that JSON (since `long-tail` a type, `ModelFacts`, read from it in one function: C13). `suggested_id` is still patched into serialized values (`src/llama.rs:128, 478`). A download's snapshot is still a `Value`, with a second user (E7). All 20 interfaces in `api.ts` remain, 3 were added there and 11 more are in `doc-store.svelte.ts`; what is retired since is under P5, and `api.ts` is split (P13). `/models/sampling` was not checked. |
| T3 | Open | About 66 uses of the nested shape against 55 of the flat one, where it was 30 against 44. Six files use both: `chat.rs`, `guards.rs`, `remote.rs`, `responses.rs`, `routes.rs`, `runpod/mod.rs`. `lib/http.ts:19-27` still accepts both. |
| T4 | Worse | About 40 keys read by name, where it was 3 (C6, E2, P2). |
| T5 | Worse, then done | `api.ts` went from 418 to 593 lines and from six areas to eleven, and is ten modules by area since `long-tail` (P13). |
| X1 | Not checked | It can't be told without running. |
| X2 | Open | The skills test still races (`e2e/skills.spec.ts:62-65`), though the product's side was narrowed in `80f10f04`. The cause of the llama-serve one (`e2e/llama-serve.spec.ts:102-135`) isn't established: a restart during a start under way, under an expect of 5 seconds, is suspected. The Rust side's own dependence on timing is C12. |
| X3 | Partly done | The search limit and the `"limit"` finish are tested (`tests/server.rs:8413-8457, 15129`). No test names a tool that doesn't exist, and none covers a turn's task that panics. |
| X4 | Open | `supervisor.rs` has four tests; `llama_serve.rs`, `flm_serve.rs` and `kokoro_serve.rs` one each; `pulls.rs` two. None covers a start that times out, or a restart during a start. |
| X5 | Open | Now 8 ignored tests (`src/sandbox.rs:2927, 3021, 3093`, `src/packages.rs:805, 881`, `src/fetch.rs:1119, 1179, 1235`). CI runs `cargo test --workspace`. |
| X6 | Worse, then done | `tests/server.rs` went from 7,703 to 20,448 lines, and is split since: 227 lines at the root, 59 files by subject under `tests/server/`. See [above](#splitting-testsserverrs-x6-where-it-would-come-apart). |
| X7 | Open | No unit tests in `turns/jobs.rs`, `turns/mod.rs`, `queue.rs`, `reply.rs`, `steer.rs`, `answer.rs`, `summary.rs`, `tools/mod.rs`, `tools/skills.rs`, `store/trainings.rs`, `store/training_asks.rs`, `store/training_files.rs`, `apps.rs`, `chat_bin.rs`, `routes.rs` or `store_routes.rs`. On the page, none for `lib/documents.ts`; `math.js` is covered only through `markdown.test.ts`. `src-tauri/src/exports.rs` was not checked. |
| X8 | Unchanged | CI runs Chromium only, and coverage is a job run by hand (`.github/workflows/ci.yml:128-130, 142-183`). The `webkit` project is defined and not run. |
| R1 | Partly done | `stop_a_loop` is gone from `run.rs`; finding loops is `src/turns/circles.rs`, with unit tests. `turns/jobs.rs` and the background path in `src/turns/tools/image.rs:418-478` (`run_job`) were read: the design is sound, they are untested, `IN_FLIGHT` was a constant and the follower written twice, both put right since (C11, C14). `sampling.rs` was not reviewed past its header. |
| R2 | Mostly done | Every `*.rs` name in the conversation core's comments resolves to a file. Stale: the header of `responses.rs`, put right since (C10), and the comments at `src/web/mod.rs:458` and `src/comfy/workflow.rs:754`. Lossy casts are covered by the workspace's `cast_possible_truncation` lint, which is still the only one of its kind. |

## Not covered

- **Conversation core.** Not read, or in outline only: `reasoning.rs`, `prompt_parts.rs`,
  `upstream.rs`, `removal.rs`, `chat_bin.rs`, `commands.rs`, `page.rs`, `page_types.rs`,
  `page_cache.rs`, `preview.rs`, `store_images.rs`, `app_pictures.rs`, `memory_routes.rs`,
  `guards.rs`, `main.rs`, and `sampling.rs` past its header. In `turns/`: `going_on.rs`,
  `progress.rs`, `context.rs`, `events.rs`, `slots.rs`, `suggest.rs`, `title.rs`, `summary.rs`,
  `again.rs`, the second half of `replay.rs` and most of `request.rs`. The tools were read in
  part. Of the store, `mod.rs`, `schema.rs`, `conversations.rs` to line 1200 and parts of
  `queue.rs` were read, and the rest only at the lines cited. Of the tests: the harness's head,
  the helpers in outline, the sleeps and about five bodies; the other 360 or so were not read.
- **Runners, sandbox and services.** In outline only: the body of `llama_models.rs`, `flm.rs`,
  `remote.rs` past its construction, `catalog.rs`, `models.rs`, `gguf.rs`, `load_log.rs`,
  `config_only.rs`, `nvml.rs`, `xrt.rs`, `system.rs`, `disk_use.rs`. Not read:
  `comfy/workflow.rs`, `lora.rs`, `nodes.rs`, `lora_manager.rs`; `runpod/fetch.rs`, `room.rs`
  and `runpod/mod.rs` from line 260; `training/config.rs`, `set.rs`, `files.rs`; `hf/files.rs`;
  the test half of every file. The sub-reviewers' areas were taken on their word beyond the
  spot-checks named: the manifests' internals, `fetch_proxy.rs`, `zip.rs`, `web/page_text.rs`,
  `speech/text.rs`, telemetry's internals, the scripts in `deploy/sandbox`. No stand-in was
  compared with the service it stands for.
- **The page's modules and tests.** Not read, or headers only: `mascot/`, `markdown.ts`,
  `markdown-math.ts`, `highlight.ts`, `math.js`, `documents.ts`, `follow-end.svelte.ts`,
  `thread-window.svelte.ts`, `list-drag.svelte.ts`, `turn-work.ts`, `find-in-chat.ts`,
  `chat-files.ts`, `files-layout.ts`, `project-tree.ts`, `pickers.ts`, `recent-chats.ts`,
  `json-doc.ts`, `reasoning.ts`, `map-style.ts`, `monitor/phases.ts`, `shortcuts.svelte.ts` and
  the second half of `doc-store.svelte.ts`. Three unit tests were read in full. Five specs were
  read in part (`skills`, `llama-serve`, `edit`, `memories`, `queue`) and the rest only through
  searches. `e2e/app/app.spec.ts` and `webdriver.ts` were not read.
- **Components.** Not read, or only searched: `QueuedMessages`, `ChatFiles`, `Rail`,
  `PreviewPanel`, `Markdown`, `CodeBlock`, `Reasoning`, `WorkThought`, `LlamaRunOptions`,
  `ModelSampling`, `ComposerPickers`, `AttachChips`, `SkillFiles`, `SwitchRow`, `TelemetryCard`,
  `DiskUseCard`, `RunPodRental`, `PodBox`, `PodChoice`, `RaiseCap`, `ToolkitAccess`,
  `LoraFolder`, `TrainingList`; the folders `mascot/`, and `charts/` and `monitor/` past
  `Overview`'s script; several of `documents/` and `memories/`; `views/Monitor.svelte`. Most
  `<style>` blocks were read only through searches, and there was no sweep for dead scoped CSS.
  Of the uncommitted speech changes, `SpeakButton.svelte` was not opened.

## For the security review

Noticed in passing and not judged.

- The two tests of "is this address public" have drifted apart: `src/fetch_proxy.rs:580-644`
  knows ranges that `src/web/guard.rs:16-51` doesn't (E9).
  They are one since `long-tail`, `is_public` in `src/net.rs`. What is left to judge is NAT64's
  well-known prefix, `64:ff9b::/96`: installs go by the IPv4 address inside, and pages, downloads
  and the map's services refuse it.
- The map tool brings in Wikipedia's text and isn't in the store's `FROM_OUTSIDE` list
  (`src/store/conversations.rs:223-230`), which gates the approval of memories (C2). It may be
  meant.
- bun's lockfile has no check of its version, and a lock without `packages` passes vacuously
  (`src/manifests/npm.rs:1085-1090`, E13).
- `/web/search` and `/web/page` have no caller in the product (`src/routes.rs:694-711`, E15),
  which bears on S1.
