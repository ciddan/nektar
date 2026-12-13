<script lang="ts">
  import { mascotAct } from './mascot/mascot'
  import { chat } from './chat.svelte'
  import { addConversation, deleteConv, openConv, refreshConversations, shownConversations, store, type ConvSummary } from './convs.svelte'
  import { hasDraft } from './drafts.svelte'
  import { jobsIn } from './jobs.svelte'
  import Icon from './Icon.svelte'
  import { ImportError, importJson } from './import'
  import { go, startNewChat } from './router.svelte'
  import { settings } from './settings.svelte'

  let { onclose }: { onclose: () => void } = $props()

  let query = $state('')

  const dayStart = () => {
    const n = new Date()
    return new Date(n.getFullYear(), n.getMonth(), n.getDate()).getTime()
  }

  const group = (t: number) => {
    const today = dayStart()
    return t >= today ? 'Today' : t >= today - 864e5 ? 'Yesterday' : 'Earlier'
  }

  const when = (c: ConvSummary) =>
    group(c.updated) === 'Earlier'
      ? new Date(c.updated).toLocaleDateString()
      : new Date(c.updated).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })

  const list = $derived(shownConversations())
  $effect(() => {
    const q = query.trim()
    const timer = setTimeout(() => void refreshConversations(q), 160)
    return () => clearTimeout(timer)
  })

  function open(c: ConvSummary) {
    if (asking === c.id) return
    void openConv(c.id)
    go('chat')
  }

  /** the chat whose row asks whether to delete it: a misclick on × deletes nothing */
  let asking = $state<string | null>(null)

  function ask(e: Event, c: ConvSummary) {
    e.stopPropagation()
    asking = c.id
  }

  function remove(e: Event, c: ConvSummary) {
    e.stopPropagation()
    asking = null
    deleteConv(c.id)
  }

  function cancel(e: Event) {
    e.stopPropagation()
    asking = null
  }

  function cancelOnEscape(e: KeyboardEvent) {
    if (e.key === 'Escape') cancel(e)
  }

  function focusOnShow(button: HTMLButtonElement) {
    button.focus()
  }

  /** a reply is being written in it, so it can't be deleted yet */
  const answering = (c: ConvSummary) => chat.busy && store.answering?.id === c.id
  /** something happened in it while it wasn't shown: Nektar looked at a picture it made */
  const unread = (c: ConvSummary) => !!c.unread && c.id !== store.cur?.id && !answering(c)

  let picker: HTMLInputElement
  let importing = $state(false)
  let importError = $state('')

  /** Makes a new conversation from an exported JSON file, and opens it. */
  async function importFile(event: Event & { currentTarget: HTMLInputElement }) {
    const file = event.currentTarget.files?.[0]
    event.currentTarget.value = '' // the same file can be picked again
    if (!file) return
    importing = true
    importError = ''
    try {
      addConversation(await importJson(file))
      go('chat')
    } catch (error) {
      importError =
        error instanceof ImportError ? error.message : 'Couldn’t import the conversation.'
    } finally {
      importing = false
    }
  }

  function startNew() {
    startNewChat()
    mascotAct('flap')
  }
</script>

<aside class="nav" aria-label="Conversations">
  <div class="nav__top">
    <span class="nav__brand">nektar</span>
    <button class="btn-icon" title="Close" onclick={onclose}><Icon name="panel" /></button>
  </div>
  <div class="nav__scroll">
    <button class="nav-new" title="Ctrl+Shift+O" onclick={startNew}><Icon name="plus-c" />New chat</button>
    <label class="navsearch">
      <Icon name="search" size="sm" />
      <input placeholder="Search conversations" bind:value={query} />
    </label>
    <div>
      {#each list as c, i (c.id)}
        {#if i === 0 || group(c.updated) !== group(list[i - 1]!.updated)}
          <div class="navlabel">{group(c.updated)}</div>
        {/if}
        {#if asking === c.id && !answering(c)}
          <div class="navsession navsession--ask" role="group" aria-label="Delete {c.title}?">
            <span title={c.title}>Delete this chat?</span>
            <button class="sbtn navask__delete" onclick={(e) => remove(e, c)} onkeydown={cancelOnEscape}
              >Delete</button
            >
            <button class="sbtn" use:focusOnShow onclick={cancel} onkeydown={cancelOnEscape}>Cancel</button>
          </div>
        {:else}
          <div
            class="navsession"
            class:is-current={c.id === store.cur?.id}
            class:is-unread={unread(c)}
            role="button"
            tabindex="0"
            onclick={() => open(c)}
            onkeydown={(e) => e.key === 'Enter' && open(c)}
          >
            <span>{c.title}</span>
            {#if hasDraft(c)}<em class="navdraft" title="A message written here, not sent yet">Draft</em>{/if}
            {#if c.queued}<em class="navdraft" title="Messages waiting to be sent here">Queued {c.queued}</em>{/if}
            {#if jobsIn(c.id).some((j) => !j.landed)}
              <span class="nav-making" title="A picture is being made in this chat"
                ><Icon name="image" size="xs" /></span
              >
            {/if}
            {#if unread(c)}
              <i class="nav-unread" title="Something new in this chat"></i>
            {/if}
            <small>{when(c)}</small>
            {#if answering(c)}
              <i class="nav-answering" title="Nektar is answering in this chat"></i>
            {:else if c.id !== store.cur?.id || store.cur.messages.length || store.convs.some((entry) => entry.id === c.id)}
              <button class="convdel" title="Delete" onclick={(e) => ask(e, c)}>×</button>
            {/if}
          </div>
        {/if}
      {:else}
        <div class="navlabel">No conversations</div>
      {/each}
    </div>
  </div>
  <div class="nav__foot">
    {#if importError}<p class="notice import-error" role="alert">{importError}</p>{/if}
    <input
      bind:this={picker}
      type="file"
      accept=".json,application/json"
      hidden
      onchange={importFile}
    />
    <button class="navitem" disabled={importing} onclick={() => picker.click()}>
      <Icon name="upload" />
      <span class="navitem__text">{importing ? 'Importing…' : 'Import a chat'}</span>
    </button>
    <button
      class="navitem"
      onclick={() => (settings.theme = settings.theme === 'dark' ? 'light' : 'dark')}
    >
      <Icon name={settings.theme === 'dark' ? 'sun' : 'moon'} />
      <span class="navitem__text">{settings.theme === 'dark' ? 'Light theme' : 'Dark theme'}</span>
    </button>
  </div>
</aside>

<style>
  .nav {
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow: hidden;
    background: var(--surface);
    border-right: 1px solid var(--line);
  }
  :global(.app:not([data-nav='open'])) .nav {
    border-right: 0;
  }
  .nav__top {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 60px;
    padding: 0 14px 0 18px;
    flex: none;
  }
  .nav__brand {
    font-family: 'Bytesized', var(--mono);
    font-size: 28px;
    line-height: 1;
    flex: 1;
    margin-top: -3px;
    white-space: nowrap;
  }
  .nav__scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 6px 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    /* the list keeps its width while its column slides open, rather than reflow */
    min-width: var(--nav-w);
  }
  .nav-new {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    height: 44px;
    border: 0;
    border-radius: 13px;
    background: var(--accent);
    color: var(--accent-ink);
    font-weight: 700;
    font-size: 14px;
    cursor: pointer;
    margin-bottom: 12px;
    white-space: nowrap;
  }
  .nav-new:hover {
    background: var(--accent-hover);
  }
  .navlabel {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 10px 4px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-muted);
    white-space: nowrap;
  }
  .navsession {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 36px;
    padding: 0 10px;
    border-radius: 10px;
    font-size: 13.5px;
    color: var(--ink-soft);
    cursor: pointer;
    white-space: nowrap;
  }
  .navsession:hover {
    background: var(--surface-2);
  }
  .navsession.is-current {
    background: var(--surface-2);
    color: var(--ink);
    font-weight: 600;
  }
  .navsession span:first-child {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .navsession small {
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .navsession.is-unread > span:first-child {
    color: var(--ink);
    font-weight: 600;
  }
  /* a picture being made in the background, and something new: beside the time */
  .nav-making {
    display: inline-flex;
    color: var(--accent-text);
  }
  .nav-unread {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }
  /* a chat with a message written and not sent, as messaging apps mark one */
  .navdraft {
    color: var(--accent-text);
    font-size: 11.5px;
    font-style: normal;
    font-weight: 600;
  }
  .navsession:hover small {
    visibility: hidden;
  }
  .convdel {
    display: none;
    position: absolute;
    right: 6px;
    top: 50%;
    transform: translateY(-50%);
    width: 22px;
    height: 22px;
    border: 0;
    border-radius: 6px;
    background: var(--surface-3);
    color: var(--ink-muted);
    cursor: pointer;
    font-size: 15px;
    line-height: 1;
  }
  .navsession:hover .convdel {
    display: block;
  }
  /* a chat asking whether to delete it, in its own row */
  .navsession--ask {
    gap: 6px;
    padding-right: 6px;
    background: var(--surface-2);
    cursor: default;
  }
  .navsession--ask span {
    font-size: 12.5px;
  }
  .navsession--ask .sbtn {
    height: 26px;
    padding: 0 9px;
    font-size: 12px;
  }
  .navask__delete {
    color: var(--del);
  }
  .nav-answering {
    position: absolute;
    right: 10px;
    top: 50%;
    width: 7px;
    height: 7px;
    margin-top: -3.5px;
    border-radius: 50%;
    background: var(--accent);
    animation: answering 1.2s ease-in-out infinite;
  }
  @keyframes answering {
    50% {
      opacity: 0.3;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .nav-answering {
      animation: none;
    }
  }
  .nav__foot {
    flex: none;
    padding: 10px 12px 12px;
    border-top: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: var(--nav-w);
  }
  /* On a phone the list is a drawer as wide as the page, which doesn't slide: the list and its
     foot fit its width, and its close button is a thumb's size. */
  @media (max-width: 700px) {
    .nav__scroll,
    .nav__foot {
      min-width: 0;
    }
    .nav__top .btn-icon {
      width: 40px;
      height: 40px;
    }
  }
  .navitem {
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    height: 40px;
    padding: 0 10px;
    border: 0;
    border-radius: 11px;
    background: transparent;
    color: var(--ink-soft);
    font-weight: 500;
    font-size: 14px;
    cursor: pointer;
    text-align: left;
    text-decoration: none;
    white-space: nowrap;
  }
  .navitem:disabled {
    cursor: progress;
    opacity: 0.6;
  }
  .import-error {
    margin: 0 0 6px;
    white-space: normal;
  }
  .navitem:hover {
    background: var(--surface-2);
    color: var(--ink);
  }
  /* Icon.svelte's svg */
  .navitem :global(.ic) {
    color: var(--icon);
  }
  .navitem__text {
    flex: 1;
  }
</style>
