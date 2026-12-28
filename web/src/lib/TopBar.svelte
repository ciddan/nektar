<script lang="ts">
  import { answeringHere, chat, type Phase } from './chat.svelte'
  import { clock, writingSeconds } from './turn-clock.svelte'
  import ChatSheet from './ChatSheet.svelte'
  import { modelName, modelRunner } from './engine.svelte'
  import { contextUse, followContext } from './context.svelte'
  import ContextMeter from './ContextMeter.svelte'
  import ContextRing from './ContextRing.svelte'
  import ConversationTitle from './ConversationTitle.svelte'
  import { store } from './convs.svelte'
  import { dismissable } from './dismissable'
  import ExportMenu from './ExportMenu.svelte'
  import { filesRailShown, openChatFileCount, toggleFilesRail } from './files-rail.svelte'
  import FilesSheet from './FilesSheet.svelte'
  import { findBar, openFindBar } from './find-bar.svelte'
  import Icon from './Icon.svelte'
  import { pathOfChat } from './projects.svelte'
  import ModelMenu from './ModelMenu.svelte'
  import { shortModelName } from './model-short-name'
  import PromptPicker from './PromptPicker.svelte'
  import { tokensAtEnd } from './reply-tokens'
  import { route } from './router.svelte'
  import { settings } from './settings.svelte'
  import { fmt, nf } from './util'
  import { viewport } from './viewport.svelte'
  import WorkViewMenu from './WorkViewMenu.svelte'

  let { ontogglenav }: { ontogglenav: () => void } = $props()

  let menuOpen = $state(false)
  /** the chat's settings sheet, on a phone */
  let sheetOpen = $state(false)
  /** the chat's files, in a sheet, on a phone */
  let filesOpen = $state(false)
  const fileCount = $derived(openChatFileCount())

  // a conversation with something in it can be renamed and exported
  const conv = $derived(route.view === 'chat' && store.cur?.messages.length ? store.cur : null)
  /** the projects the open chat is in, from the top, named before its title */
  const path = $derived(pathOfChat(conv))

  const TITLES = { chat: '', files: 'Files', prompts: 'Prompts', skills: 'Skills', documents: 'Documents', models: 'Models', monitor: 'Monitor', settings: 'Settings' }
  const title = $derived(route.view === 'chat' ? (store.cur?.title ?? 'New chat') : TITLES[route.view])

  const PILL: Record<Phase, { s: string; text: string }> = {
    idle: { s: 'idle', text: 'Ready' },
    waiting: { s: 'loading', text: 'Waiting for ComfyUI' },
    loading: { s: 'loading', text: 'Loading the model' },
    reading: { s: 'reading', text: 'Reading the prompt' },
    retrying: { s: 'loading', text: 'Trying again' },
    thinking: { s: 'tool', text: 'Thinking' },
    writing: { s: 'gen', text: 'Writing' },
    calling: { s: 'gen', text: 'Writing tool calls' },
    searching: { s: 'tool', text: 'Searching the web' },
    locating: { s: 'tool', text: 'Finding places' },
    running: { s: 'tool', text: 'Running code' },
    cloning: { s: 'tool', text: 'Cloning a repository' },
    installing: { s: 'tool', text: 'Installing packages' },
    downloading: { s: 'tool', text: 'Downloading a file' },
    generating: { s: 'tool', text: 'Making a picture' },
    summarizing: { s: 'tool', text: 'Summarizing' },
    error: { s: 'idle', text: 'Error' },
    stopped: { s: 'idle', text: 'Stopped' },
  }
  const pill = $derived(PILL[chat.phase])

  /** what the model chip says: the model's family and size, coloured by the runner it is on */
  const RUNNERS = { flm: 'the NPU (FastFlowLM)', 'llama.cpp': 'llama.cpp', remote: 'a remote API' }
  const modelTitle = $derived.by(() => {
    if (!settings.model) return 'Choose a model'
    const runner = modelRunner(settings.model)
    return modelName(settings.model) + (runner ? ', on ' + RUNNERS[runner] : '')
  })
  followContext(() => conv)
  const use = $derived(conv && contextUse(conv))

  // the sheet belongs to its conversation, and to a phone's width
  $effect(() => {
    if (!conv || !viewport.narrow) {
      sheetOpen = false
      filesOpen = false
    }
  })

  // while a reply streams the counts tick every quarter second; after it, the last turn's stats
  let now = $state(performance.now())
  $effect(() => {
    if (!chat.busy) return
    const timer = setInterval(() => (now = performance.now()), 250)
    return () => clearInterval(timer)
  })
  const liveTps = $derived.by(() => {
    const elapsed = writingSeconds(now)
    return elapsed > 0.5 && clock.tokens > 1 ? (clock.tokens - 1) / elapsed : 0
  })
  const answered = $derived(store.cur?.messages.findLast((m) => m.role === 'assistant' && m.stats))
  const last = $derived(answered?.stats)
  const held = $derived(answered && tokensAtEnd(answered))
</script>

<!-- what the reply is doing, with its numbers: in the bar, or in the phone's sheet -->
{#snippet stats()}
  {#if answeringHere()}
    {#if chat.phase === 'retrying'}
      <span>the model didn't answer: trying again</span>
    {:else if clock.firstToken}
      <span title="Live estimate: counts the pieces of text received"><b>~{nf(clock.tokens)}</b> tokens</span>
      <span><b>{liveTps ? '~' + fmt(liveTps) : '-'}</b> tok/s</span>
    {:else if chat.phase === 'waiting'}
      <span>ComfyUI has the GPU · <b>{fmt((now - clock.started) / 1000)} s</b></span>
    {:else if chat.phase === 'loading'}
      <span>loading the model · <b>{fmt((now - clock.loading) / 1000)} s</b></span>
    {:else if chat.phase === 'summarizing'}
      <span>summarizing the earlier messages · <b>{fmt((now - clock.started) / 1000)} s</b></span>
    {:else}
      <span>reading the prompt · <b>{fmt((now - clock.reading) / 1000)} s</b></span>
    {/if}
  {:else if last}
    {#if held}
      <span title="What the model had read and written as the last reply ended"
        ><b>{held.approx ? '~' : ''}{nf(held.tokens)}</b> tokens</span
      >
    {/if}
    {#if last.pps}<span><b>{fmt(last.pps)}</b> pp/s</span>{/if}
    <span><b>{last.tps ? (last.approx ? '~' : '') + fmt(last.tps) : '-'}</b> tok/s</span>
  {/if}
{/snippet}

<header class="top" class:top--phone={viewport.narrow}>
  <button class="btn-icon" title="Conversations" onclick={ontogglenav}><Icon name="panel" /></button>
  {#if viewport.narrow}
    <!-- the pill's dot, without its words, while Nektar answers -->
    {#if route.view === 'chat' && pill.s !== 'idle'}
      <span class="dot" data-s={pill.s} role="img" aria-label={pill.text} title={pill.text}></span>
    {/if}
  {:else}
    <span class="top__brand">Nektar</span><span class="top__sep"></span>
  {/if}
  {#if conv && path.length && !viewport.narrow}
    <span class="top__project" title="In the project {path.map((p) => p.name).join(' / ')}">
      <Icon name="folder" size="sm" />
      {#each path as p (p.id)}
        <span class="top__project-name">{p.name}</span><span aria-hidden="true">/</span>
      {/each}
    </span>
  {/if}
  {#if conv}
    <ConversationTitle {title} />
  {:else}
    <span class="top__title">{title}</span>
  {/if}
  <span class="top__spacer"></span>
  {#if viewport.narrow}
    {#if conv}
      <!-- the find bar (FindBar.svelte), as Ctrl+F opens it on a computer -->
      <button
        class="btn-icon"
        aria-label="Find in this chat"
        aria-expanded={findBar.open}
        title="Find in this chat"
        onclick={openFindBar}><Icon name="search" /></button
      >
      <button
        class="files-btn"
        aria-label="Files in this chat: {fileCount}"
        aria-haspopup="dialog"
        aria-expanded={filesOpen}
        title="Files in this chat"
        onclick={() => (filesOpen = true)}><Icon name="files" size="sm" />{fileCount}</button
      >
    {/if}
    {#if conv && use}
      <button
        class="chat-settings"
        class:full={use.full}
        aria-label="Chat settings"
        aria-haspopup="dialog"
        aria-expanded={sheetOpen}
        title={use.size ? `Context: ${Math.round(use.share * 100)}% in use` : 'Chat settings'}
        onclick={() => (sheetOpen = true)}
      >
        {#if use.size}<ContextRing share={use.share} />{:else}<Icon name="gear" size="sm" />{/if}
        <Icon name="chev" size="sm" />
      </button>
    {/if}
  {:else}
    {#if conv}
      <WorkViewMenu />
      <ExportMenu {conv} />
      <span class="top__model">
        <button
          class="chip model-chip"
          data-runner={settings.model ? modelRunner(settings.model) : null}
          aria-label={'Model: ' + (settings.model ? modelName(settings.model) : 'Choose a model')}
          aria-expanded={menuOpen}
          title={modelTitle}
          use:dismissable={{ open: menuOpen, close: () => (menuOpen = false) }}
          onclick={() => (menuOpen = !menuOpen)}
        >
          <Icon name="chip" size="sm" /><span
            >{settings.model ? shortModelName(modelName(settings.model)) : 'Choose a model'}</span
          ><Icon name="chev" size="sm" />
        </button>
        <ModelMenu open={menuOpen} top onpick={() => (menuOpen = false)} />
      </span>
      <PromptPicker top />
      <ContextMeter {conv} />
    {/if}
    <span class="pill" data-s={pill.s}><i></i><span>{pill.text}</span></span>
    <span class="top__meta chat-only">{@render stats()}</span>
    {#if conv}
      <button
        class="chip files-btn"
        aria-label="Files in this chat: {fileCount}"
        aria-pressed={filesRailShown()}
        title="Files in this chat"
        onclick={toggleFilesRail}><Icon name="files" size="sm" /><b>{fileCount}</b></button
      >
    {/if}
  {/if}
</header>
{#if sheetOpen && conv}
  <ChatSheet {conv} {stats} onclose={() => (sheetOpen = false)} />
{/if}
{#if filesOpen && conv}
  <FilesSheet onclose={() => (filesOpen = false)} />
{/if}

<style>
  .top {
    position: relative;
    z-index: 3;
    container-type: inline-size;
    display: flex;
    align-items: center;
    gap: 12px;
    height: 60px;
    flex: none;
    padding: 0 18px;
  }
  .top__brand {
    font-family: 'Bytesized', var(--mono);
    font-size: 22px;
    font-weight: 400;
    line-height: 1;
    margin-top: -2px;
  }
  .top__sep {
    width: 1px;
    height: 20px;
    background: var(--line);
  }
  /* the title, or ConversationTitle.svelte's button that renames it */
  .top :global(.top__title) {
    color: var(--ink-muted);
    font-size: 15px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }
  /* the open chat's project, before its title */
  .top__project {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 0 1 auto;
    min-width: 0;
    max-width: 30%;
    color: var(--ink-muted);
    font-size: 14px;
    font-weight: 500;
    white-space: nowrap;
  }
  /* a long path keeps its last project, and shortens those it is inside */
  .top__project-name {
    flex: 0 100 auto;
    min-width: 1.5em;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .top__project-name:nth-last-child(2) {
    flex-shrink: 1;
  }
  .top__spacer {
    flex: 1;
  }
  .top__model {
    position: relative;
    min-width: 0;
  }
  /* The model chip is this bar's, the prompt chip PromptPicker.svelte's: both are shown only in
     a chat with messages, and give way as the bar narrows. */
  .top :global(.prompt-picker) {
    min-width: 0;
  }
  .top :global(.chip) {
    max-width: 100%;
  }
  .top :global(.chip > span) {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .top :global(.prompt-picker .chip > span) {
    max-width: 15ch;
  }
  /* The model chip's icon and edge in its runner's colour: green the NPU's, orange llama.cpp's,
     blue a remote API's. Its name stays in the bar's ink. */
  .model-chip[data-runner] {
    --runner: var(--ink-muted);
    border-color: color-mix(in srgb, var(--runner) 45%, var(--line));
  }
  .model-chip[data-runner] > :global(svg:first-child) {
    color: var(--runner);
  }
  .model-chip[data-runner='flm'] {
    --runner: var(--add);
  }
  .model-chip[data-runner='llama.cpp'] {
    --runner: var(--accent);
  }
  .model-chip[data-runner='remote'] {
    --runner: var(--info);
  }
  .top :global(.model-chip > span) {
    max-width: 18ch;
  }
  /* ModelMenu.svelte's menu */
  .top__model :global(.menu--top) {
    max-width: min(520px, 54cqw);
  }

  /* what the reply is doing */
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 13px;
    border-radius: 999px;
    border: 1px solid var(--line);
    background: var(--surface);
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-soft);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .pill i,
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ink-muted);
  }
  /* a model loading: neutral, as it isn't the model's work yet */
  .pill[data-s='loading'] i,
  .dot[data-s='loading'] {
    background: var(--ink-soft);
    box-shadow: 0 0 0 4px var(--line);
    animation: pulse 1.4s infinite;
  }
  .pill[data-s='reading'] i,
  .dot[data-s='reading'] {
    background: var(--info);
    box-shadow: 0 0 0 4px var(--info-tint);
  }
  .pill[data-s='gen'] i,
  .dot[data-s='gen'] {
    background: var(--accent);
    box-shadow: 0 0 0 4px var(--accent-tint);
    animation: pulse 1.4s infinite;
  }
  .pill[data-s='tool'] i,
  .dot[data-s='tool'] {
    background: var(--violet);
    box-shadow: 0 0 0 4px var(--violet-tint);
  }
  @keyframes pulse {
    50% {
      box-shadow: 0 0 0 7px transparent;
    }
  }
  .top :global(.chip),
  .top .pill {
    display: none;
  }
  :global(.app[data-chat='on']) .top :global(.chip),
  :global(.app[data-chat='on']) .top .pill {
    display: inline-flex;
  }
  :global(.app:not([data-view='chat'])) .top :global(.chip),
  :global(.app:not([data-view='chat'])) .top .pill,
  :global(.app:not([data-view='chat'])) .top .chat-only {
    display: none !important;
  }
  .top .chat-only {
    display: none;
  }
  :global(.app[data-chat='on'][data-view='chat']) .top .chat-only {
    display: inline-flex;
  }
  @container (max-width: 825px) {
    :global(.app[data-chat='on'][data-view='chat']) .top .chat-only {
      display: none;
    }
  }
  @container (max-width: 570px) {
    .top .top__brand,
    .top .top__sep,
    :global(.app[data-chat='on']) .top .pill {
      display: none;
    }
  }
  @container (max-width: 420px) {
    .top :global(.chip) {
      gap: 5px;
      padding: 0 8px;
    }
    .top :global(.chip > span) {
      display: none;
    }
  }
  /* A phone's width: the button for the conversations, the title, and the buttons for finding
     in the chat, its files and its settings (ChatSheet.svelte), each a thumb's size. The title gives way first; while it is
     renamed, it has the whole bar. */
  .top--phone {
    gap: 6px;
    height: 56px;
    padding: 0 8px;
  }
  .top--phone .btn-icon {
    width: 40px;
    height: 40px;
    flex: none;
  }
  .top--phone :global(.top__title) {
    flex: 0 1 auto;
    line-height: 40px;
  }
  .top--phone :global(.title-button) {
    padding: 0 4px;
  }
  .top--phone :global(.rename) {
    flex: 1;
  }
  .top--phone:has(:global(.rename)) :is(.btn-icon, .dot, .top__spacer, .chat-settings, .files-btn) {
    display: none;
  }
  .dot {
    flex: none;
    margin: 0 2px 0 4px;
    border-radius: 50%;
  }
  .chat-settings {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 40px;
    flex: none;
    padding: 0 9px 0 10px;
    border: 1px solid var(--line);
    border-radius: 11px;
    background: var(--surface);
    color: var(--ink-muted);
    cursor: pointer;
  }
  /* the chat's files: a sheet's button on a phone, the rail's chip beside the stats */
  .top--phone .files-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 40px;
    flex: none;
    padding: 0 11px;
    border: 1px solid var(--line);
    border-radius: 11px;
    background: var(--surface);
    color: var(--ink-soft);
    font-size: 13px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }
  .files-btn b {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .files-btn[aria-pressed='true'] {
    background: var(--surface-2);
    color: var(--accent-text);
  }
  .chat-settings.full {
    color: var(--warn-text);
  }
  .chat-settings :global(.ic) {
    color: var(--ink-muted);
  }

  .top__meta {
    font-size: 12.5px;
    color: var(--ink-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    align-items: center;
    gap: 10px;
  }
  .top__meta b {
    color: var(--ink-soft);
    font-weight: 600;
  }
</style>
