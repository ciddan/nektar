<script lang="ts">
  import { chat, type Phase } from './chat.svelte'
  import { modelName } from './engine.svelte'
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

  const TITLES = { chat: '', prompts: 'Prompts', models: 'Models', monitor: 'Monitor', settings: 'Settings' }
  const title = $derived(route.view === 'chat' ? (store.cur?.title ?? 'New chat') : TITLES[route.view])

  const PILL: Record<Phase, { s: string; text: string }> = {
    idle: { s: 'idle', text: 'Ready' },
    loading: { s: 'loading', text: 'Loading the model' },
    reading: { s: 'reading', text: 'Reading the prompt' },
    thinking: { s: 'tool', text: 'Thinking' },
    writing: { s: 'gen', text: 'Writing' },
    searching: { s: 'tool', text: 'Searching the web' },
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
  <span class="pill" data-s={pill.s}><i></i><span>{pill.text}</span></span>
  <span class="top__meta chat-only">
    {#if chat.busy}
      {#if chat.tFirst}
        <span title="Live estimate: counts the pieces of text received"><b>~{nf(chat.tokens)}</b> tokens</span>
        <span><b>{liveTps ? '~' + fmt(liveTps) : '-'}</b> tok/s</span>
      {:else}
        {#if chat.phase === 'loading'}
          <span>loading the model · <b>{fmt((now - chat.t0) / 1000)} s</b></span>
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
