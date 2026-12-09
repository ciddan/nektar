<script lang="ts">
  import { answeringHere, chat, type Phase } from './chat.svelte'
  import { modelName } from './engine.svelte'
  import ContextMeter from './ContextMeter.svelte'
  import ConversationTitle from './ConversationTitle.svelte'
  import { store } from './convs.svelte'
  import ExportMenu from './ExportMenu.svelte'
  import Icon from './Icon.svelte'
  import ModelMenu from './ModelMenu.svelte'
  import PromptPicker from './PromptPicker.svelte'
  import { route } from './router.svelte'
  import { settings } from './settings.svelte'
  import { fmt, nf } from './util'

  let { ontogglenav }: { ontogglenav: () => void } = $props()

  let menuOpen = $state(false)

  // a conversation with something in it can be renamed and exported
  const conv = $derived(route.view === 'chat' && store.cur?.messages.length ? store.cur : null)

  const TITLES = { chat: '', prompts: 'Prompts', skills: 'Skills', models: 'Models', monitor: 'Monitor', settings: 'Settings' }
  const title = $derived(route.view === 'chat' ? (store.cur?.title ?? 'New chat') : TITLES[route.view])

  const PILL: Record<Phase, { s: string; text: string }> = {
    idle: { s: 'idle', text: 'Ready' },
    waiting: { s: 'loading', text: 'Waiting for ComfyUI' },
    loading: { s: 'loading', text: 'Loading the model' },
    reading: { s: 'reading', text: 'Reading the prompt' },
    thinking: { s: 'tool', text: 'Thinking' },
    writing: { s: 'gen', text: 'Writing' },
    searching: { s: 'tool', text: 'Searching the web' },
    summarizing: { s: 'tool', text: 'Summarizing' },
    error: { s: 'idle', text: 'Error' },
    stopped: { s: 'idle', text: 'Stopped' },
  }
  const pill = $derived(PILL[chat.phase])

  // while a reply streams the counts tick every quarter second; after it, the last turn's stats
  let now = $state(performance.now())
  $effect(() => {
    if (!chat.busy) return
    const timer = setInterval(() => (now = performance.now()), 250)
    return () => clearInterval(timer)
  })
  const liveTps = $derived.by(() => {
    const elapsed = chat.tFirst ? (now - chat.tFirst) / 1000 : 0
    return elapsed > 0.5 && chat.tokens > 1 ? (chat.tokens - 1) / elapsed : 0
  })
  const last = $derived(store.cur?.messages.findLast((m) => m.role === 'assistant' && m.stats)?.stats)
</script>

<svelte:window onclick={() => (menuOpen = false)} />

<header class="top">
  <button class="btn-icon" title="Conversations" onclick={ontogglenav}><Icon name="panel" /></button>
  <span class="top__brand">Nektar</span><span class="top__sep"></span>
  {#if conv}
    <ConversationTitle {title} />
  {:else}
    <span class="top__title">{title}</span>
  {/if}
  <span class="top__spacer"></span>
  {#if conv}
    <ExportMenu {conv} />
    <span class="top__model">
      <button
        class="chip"
        aria-label={'Model: ' + (settings.model ? modelName(settings.model) : 'Choose a model')}
        aria-expanded={menuOpen}
        title={settings.model ? modelName(settings.model) : 'Choose a model'}
        onclick={(e) => {
          e.stopPropagation()
          menuOpen = !menuOpen
        }}
      >
        <Icon name="chip" size="sm" /><span>{settings.model ? modelName(settings.model) : 'Choose a model'}</span><Icon
          name="chev"
          size="sm"
        />
      </button>
      <ModelMenu open={menuOpen} top onpick={() => (menuOpen = false)} />
    </span>
    <PromptPicker top />
  {/if}
  {#if conv}<ContextMeter {conv} />{/if}
  <span class="pill" data-s={pill.s}><i></i><span>{pill.text}</span></span>
  <span class="top__meta chat-only">
    {#if answeringHere()}
      {#if chat.tFirst}
        <span title="Live estimate: counts the pieces of text received"><b>~{nf(chat.tokens)}</b> tokens</span>
        <span><b>{liveTps ? '~' + fmt(liveTps) : '-'}</b> tok/s</span>
      {:else}
        {#if chat.phase === 'waiting'}
          <span>ComfyUI has the GPU · <b>{fmt((now - chat.t0) / 1000)} s</b></span>
        {:else if chat.phase === 'loading'}
          <span>loading the model · <b>{fmt((now - chat.tLoad) / 1000)} s</b></span>
        {:else if chat.phase === 'summarizing'}
          <span>summarizing the earlier messages · <b>{fmt((now - chat.t0) / 1000)} s</b></span>
        {:else}
          <span>reading the prompt · <b>{fmt((now - chat.tRead) / 1000)} s</b></span>
        {/if}
      {/if}
    {:else if last}
      <span><b>{nf((last.prompt ?? 0) + (last.out ?? 0))}</b> tokens</span>
      {#if last.pps}<span><b>{fmt(last.pps)}</b> pp/s</span>{/if}
      <span><b>{last.tps ? (last.approx ? '~' : '') + fmt(last.tps) : '-'}</b> tok/s</span>
    {/if}
  </span>
</header>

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
  .pill i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ink-muted);
  }
  /* a model loading: neutral, as it isn't the model's work yet */
  .pill[data-s='loading'] i {
    background: var(--ink-soft);
    box-shadow: 0 0 0 4px var(--line);
    animation: pulse 1.4s infinite;
  }
  .pill[data-s='reading'] i {
    background: var(--info);
    box-shadow: 0 0 0 4px var(--info-tint);
  }
  .pill[data-s='gen'] i {
    background: var(--accent);
    box-shadow: 0 0 0 4px var(--accent-tint);
    animation: pulse 1.4s infinite;
  }
  .pill[data-s='tool'] i {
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
