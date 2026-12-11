# 5. How the UI code is factored

**Gain:** medium to low. **Effort:** small. Nothing here is wrong; these are places where the
structure makes the code harder to follow than it needs to be.

## What works

- **State and views are separate.** Each area has a `*.svelte.ts` module that owns its state and
  its server calls (`convs`, `chat`, `drafts`, `skills`, `engine`, `settings`, `llama-serve`,
  `flm-serve`, `remote-api`, `sandbox`, `web-providers`), and components read from them. A
  component rarely calls `fetch` itself.
- **The comments say why.** Almost every function and `$effect` has a sentence on what it is for,
  which makes `chat.svelte.ts` readable despite the timing state it carries.
- **Strict TypeScript, kept strict.** No `any`, no `@ts-ignore`, two lint suppressions in the
  whole tree, both explained.
- **Line counts overstate the components.** Scoped CSS is a third to a half of the larger files:
  `Chat.svelte` is 464 lines of script and markup and 346 of styles.
- **Effects are few.** Under 30 `$effect` calls in the whole page, 6 of them in `Chat.svelte`,
  each with a stated purpose and `untrack` where it matters.

## 1. `Chat.svelte` is three components

[`Chat.svelte`](../../web/src/views/Chat.svelte) holds the thread, the composer, and the user's
message, with their state side by side in one script block:

| Part | Lines of markup | State it owns |
|------|-----------------|---------------|
| The user's message: attachments, pictures, edit, branch switch, actions | 258 to 316 | `editing`, `enlarged` |
| The composer: options menu, skills, textarea, send button, hint line, file pickers | 337 to 447 | `plusOpen`, `hint`, `input`, the pickers, paste and drop handling, `send` |
| The thread: scrolling, stick-to-end, the jump button | the rest | `stickToEnd`, `lastTop`, `farFromEnd` |

An assistant's message is already its own component (`AssistantMessage.svelte`, 245 lines before
its styles). The user's message is inline, so the two sides of a conversation are built
differently for no reason a reader can see. Extract `UserMessage.svelte` and `Composer.svelte`;
`Chat.svelte` keeps the list, the scrolling and the lightbox, and drops to about 150 lines of
script and markup.

`send()` (line 81) would move with the composer. It is also worth splitting: it mixes "should
this click stop instead", four reasons not to send with their messages, and the sending.

### What was done

`Chat.svelte` is the thread: the list of messages, the scrolling, the pictures shown large and
the empty chat's pickers, in 152 lines of script and markup (it had 464).

- [`UserMessage.svelte`](../../web/src/lib/UserMessage.svelte) is the user's message, built as
  `AssistantMessage.svelte` is: what was attached, the text, the actions. Which message is being
  edited stays with the thread, as only one is at a time; the message is told, and asks.
- [`Composer.svelte`](../../web/src/lib/Composer.svelte) is the message box: the draft, the
  options menu, the hint line, the file pickers, and files dropped or pasted. It tells the
  thread that a message is on its way, and that one was held back for want of a model. The
  button back to the thread's end is still the thread's, handed to the composer to place above
  the box.
- `send()` is three functions: `press()` (stop, or send), `whyNot()` (the four reasons, in
  their order, each with its message) and `send()`.

Nothing a user sees changed. The markup and class names are the same, so the browser tests pass
as they were (147 in Chromium, 14 in the desktop app), and screenshots of 14 scenes at two
widths (the empty chat, the options menu, a message with a document and a picture, the message
being edited, the thread far from its end, Settings) are the same pixel for pixel before and
after.

## 2. `Settings.svelte` has six cards inline and two extracted

[`Settings.svelte`](../../web/src/views/Settings.svelte) renders General, Model, Connection,
Remote API, flm serve, llama.cpp, ComfyUI and System as inline blocks of 20 to 100 lines each
(lines 115 to 610), and Web search and Sandbox as components (`WebSearchCard`, `SandboxCard`).
Its script holds the derived state for all the inline ones: `serveState`, `serveNote`, `owned`,
`routerState`, `routerNote`, `routerOwned`, `remoteState`, and so on.

Follow the pattern the two extracted cards set: `FlmServeCard`, `LlamaServeCard`, `ComfyCard`,
`RemoteApiCard`, each with its own derived state beside its markup. The state modules they need
already exist. `Settings.svelte` becomes a list of cards.

### What was done

The four cards are components in `web/src/lib`, each with its derived state beside its markup:
`RemoteApiCard`, `FlmServeCard`, `LlamaServeCard` and `ComfyCard`. `Settings.svelte` holds
General, Model, Connection and System, which are 20 to 55 lines each and have no state of their
own beyond Connection's, and lists the six cards between them (177 lines of script and markup;
it had 616).

What the cards shared moved to where each can reach it: the words for a server's state
(`serveStateText`, `runners.ts`), an empty field as null (`textOrNull`, `util.ts`), whether
there is a llama.cpp card (`hasLlamaCard`, `llama-serve.svelte.ts`, which the ComfyUI card asks
too), and the two styles for a warning and for a server's output (`controls.css`, in place of
the copies in `Settings.svelte` and `WebSearchCard.svelte`).

Still as it was: Settings loads the three runners' status when it opens, as its "Check again"
button does, and the cards read it.

## 3. A turn's start is written four times

In [`chat.svelte.ts`](../../web/src/lib/chat.svelte.ts), `summaryBefore`, `compactNow`,
`replyTurn` and `joinTurn` each begin with the same block:

```ts
chat.busy = true
chat.replying = ...
chat.compactFailed = null
chat.t0 = performance.now()
chat.tFirst = 0
chat.tokens = 0
chat.tAway = 0
chat.awaySince = 0
```

with small differences in which lines are present (`joinTurn` and `replyTurn` also set `tRead`).
A `begin(replying: boolean)` that resets the clock, and a matching `finish(phase)`, would make
the differences between the four visible, and would make it harder to add a timing field and
reset it in three of four places.

The timing fields themselves (`t0`, `tLoad`, `tRead`, `tFirst`, `tokens`, `tAway`, `awaySince`)
are a second concern inside `chat`: a `clock` object with `start()`, `counted()` and
`writingSeconds()` would group them, and `enterPhase` would call into it.

### What was done

The start is written once. `begin(replying)` in `chat.svelte.ts` marks the page busy, clears the
last summary's failure, starts the clock and makes what stops the turn; `finish(phase)` undoes
it. The four callers now differ only in what the code shows: whether a reply is written,
whether the conversation is marked as answering, and the phase they start in. `summaryBefore`
went from 29 lines to 11.

The times are a module of their own,
[`turn-clock.svelte.ts`](../../web/src/lib/turn-clock.svelte.ts): a `clock` with `started`,
`loading`, `reading`, `firstToken`, `tokens`, `away` and `awaySince` (they were `t0`, `tLoad`,
`tRead`, `tFirst`, `tokens`, `tAway`, `awaySince` on `chat`), and `startClock`, `loadBegan`,
`readBegan`, `tokenCame`, `leftWriting` and `writingSeconds`. `enterPhase` is six lines that
call into it. The top bar and the Monitor read `clock`.

One thing a user could see changed: a summary's turn never reset when the reading began, so
"reading the prompt" in one could count from the turn before. `startClock` sets every time.

Five unit tests in `turn-clock.test.ts` cover the clock, time away from writing included.

## 4. Three wrappers around `fetch`

`api.ts` has `getJson` and `postJson`; `store-api.ts` has `request` and `write`; `turns-api.ts`
has `ask`. Each adds the page header and turns a failed response into an `Error` through
`errorText`, with small differences: `getJson` takes the header as an argument and most callers
pass `PAGE`; the other two always add it; `ask` throws a `TurnError` with the status.

One `request(path, init)` that always sends the header and always throws an error carrying the
status would serve all three, and would make
[finding 4 of the security review](02-page-authority-and-hardening.md#4-reads-that-make-the-server-act-without-the-pages-header)
(require the header everywhere) a non-event for the page.

`api.ts` is also 300 lines of interfaces followed by 290 lines of functions for six unrelated
areas (models, llama.cpp, Hugging Face, serve settings, remote, web, sandbox). If the types stay
hand-written, split it by area beside the state module that uses each part.

### What was done

[`http.ts`](../../web/src/lib/http.ts) has the one `request(path, init)`: it always sends the
page's header and throws a `RequestError` that carries the status. `getJson` and `postJson` are
two lines each on top of it. `api.ts`, `store-api.ts` and `turns-api.ts` have no `fetch` and no
wrapper of their own left; `TurnError` is gone, and reading a draft tells "none kept" from a
failure by the error's status. The five functions in `api.ts` that wrote out their own `fetch`
(`removeModel`, `beginPull`, `cancelPull`, `cancelLlamaPull` and `postJson` itself) use it too,
which took 50 lines off the file.

Every request the page makes now has the header, `/health`, `/v1/models` and `/profile`
included, so requiring it on more routes changes nothing for the page. The two `EventSource`s
that follow a download can't send a header, and are as they were.

Seven unit tests in `http.test.ts` cover the header, the caller's own headers beside it, and
a refusal in each of the server's two shapes.

`api.ts` is not split by area: its interfaces are the ones finding 7 would have the server
write, and splitting them first would be moving what is to be deleted.

## 5. Small things

- **Messages that still say FLM.** "flm serve is not answering" appears in `Chat.svelte` line 93,
  `MessageEditor.svelte` line 36, `ModelMenu.svelte` line 56 and `Models.svelte` line 160. With
  three runners, the first three are wrong whenever the chosen model isn't FLM's. `engine`
  knows which runners answer; say which one doesn't, or "No model runner is answering".
- **Menus close through a window click handler plus `stopPropagation`** in `Chat.svelte`,
  `Sidebar.svelte`, `TopBar.svelte` and `ExportMenu.svelte`. One `use:clickOutside` action, or
  the Popover API, would replace the pattern and the bugs it invites when a new menu forgets one
  half.
- **Lint warnings.** Three `no-shadow` warnings from oxlint: `turn` in
  `monitor/ContextCard.svelte` lines 49 and 85, `download` in `e2e/skills.spec.ts` line 244.
- **Exports nothing imports.** `tokenEstimate` (`attachments.svelte.ts`), `LlamaRole` and
  `LlamaFacts` (`api.ts`), `ComfyDoc` (`comfy-metadata.ts`), and a dozen types and helpers used
  only inside their own module (`msgText`, `guessTokens`, `splitBranch`, `fromStored`,
  `conversationPath`, `RUNNERS`). Drop the `export` where the module is the only user, and
  delete `tokenEstimate` if nothing calls it.
- **`math.js` is plain JavaScript in a strict TypeScript tree**, minified in style, with its
  types in a four-line `.d.ts`. Its header says it is carried over unchanged on purpose. That is
  a fair choice for vendored code; it is also the least reviewable file on the path from model
  output to `{@html}`. If it stays as it is, it deserves the hostile-input tests in
  [04](04-tests-and-coverage.md) more than any other file.

### What was done

- **The wording.** `engine.online` is false when no runner answers, whichever they are, so the
  composer's hint, the message editor and the model menu say "No model runner is answering",
  from one constant in `engine.svelte.ts`. The FLM catalog's own notice, which is about
  `flm serve`, keeps its words.
- **The menus.** One action, [`clickElsewhere`](../../web/src/lib/click-elsewhere.ts), closes a
  menu on a click anywhere but in the element it is on. The model menu (in the top bar and in
  an empty chat), the export menu, the composer's options and the prompt picker use it, and
  none stops a click from spreading any more. It also fixes what the old pattern got wrong:
  a click on one menu's button was stopped before the window heard it, so another menu that
  was open stayed open beside it. A browser test opens two in turn.
  `Sidebar.svelte`'s `stopPropagation` is not a menu's: it keeps a click on a row's button from
  opening the row's chat, and stays.
- **Lint warnings.** None are left: the three shadowed names are renamed.
- **Exports.** Eleven values that only their own module uses are no longer exported
  (`tokenEstimate`, `splitBranch`, `fromStored`, `conversationPath`, `attachmentPath`,
  `RUNNERS`, `NEW_CHAT`, two size limits, and `http.ts`'s header and `errorText`). Types that
  an exported function or interface names stay exported.
- **`math.js`** is as it was, by its header's choice.
