<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { loadKokoroServe } from './lib/kokoro-serve.svelte'
  import { chat } from './lib/turn-state.svelte'
  import { noteViewed } from './lib/chat-switch.svelte'
  import ChatSwitcher from './lib/ChatSwitcher.svelte'
  import { newConv, refreshConversations, store } from './lib/convs.svelte'
  import { loadBin } from './lib/bin.svelte'
  import { loadProjects } from './lib/projects.svelte'
  import { refresh } from './lib/engine.svelte'
  import FilesRail from './lib/FilesRail.svelte'
  import { filesRailShown } from './lib/files-rail.svelte'
  import { loadServe } from './lib/flm-serve.svelte'
  import { loadJobs } from './lib/jobs.svelte'
  import { resumePull } from './lib/model-library.svelte'
  import Rail from './lib/Rail.svelte'
  import PreviewPanel from './lib/PreviewPanel.svelte'
  import QuickOpen from './lib/QuickOpen.svelte'
  import { closePreview, preview } from './lib/preview.svelte'
  import { followAddress, route, showChatInAddress, startNewChat } from './lib/router.svelte'
  import { reloadSettings } from './lib/settings-sync.svelte'
  import { flushWrites, saveErrors, sendWritesLeaving } from './lib/store-writes.svelte'
  import Sidebar from './lib/Sidebar.svelte'
  import { mascotAct } from './lib/mascot/mascot'
  import Sprite from './lib/Sprite.svelte'
  import TopBar from './lib/TopBar.svelte'
  import { viewport } from './lib/viewport.svelte'
  import Chat from './views/Chat.svelte'
  import Documents from './views/Documents.svelte'
  import Files from './views/Files.svelte'
  import Models from './views/Models.svelte'
  import Monitor from './views/Monitor.svelte'
  import Prompts from './views/Prompts.svelte'
  import Skills from './views/Skills.svelte'
  import Settings from './views/Settings.svelte'
  import { shownQueue } from './lib/queue.svelte'
  import { watchTrainings } from './lib/training-watch.svelte'

  let navOpen = $state(false)
  const toggleNav = () => (navOpen = !navOpen)
  let sidebar = $state<Sidebar>()

  /** The quick-open box's last row: the sidebar searches the messages for what was typed. */
  function searchMessages(text: string) {
    navOpen = true
    sidebar?.search(text)
  }

  // At a phone's width the conversation list covers the page instead of pushing it aside, and
  // choosing a conversation or another view closes it
  $effect(() => {
    void store.cur?.id
    void route.view
    if (viewport.narrow) navOpen = false
  })

  if (!store.cur) newConv()
  // the address may name a conversation: a page opened again shows the one it showed
  followAddress()
  $effect(showChatInAddress)
  // the chat shown goes first among those Ctrl+Tab switches to
  $effect(noteViewed)

  // a page belongs to its conversation: another one closes the panel
  $effect(() => {
    void store.cur?.id
    closePreview()
  })

  /** Ctrl+Shift+O (⌘⇧O on a Mac) starts a new chat, ready to write in, from anywhere. */
  async function newChatOnShortcut(event: KeyboardEvent) {
    const modifier = event.ctrlKey || event.metaKey
    if (!modifier || !event.shiftKey || event.altKey || event.key.toLowerCase() !== 'o') return
    event.preventDefault()
    if (event.repeat) return
    startNewChat()
    mascotAct('flap')
    await tick()
    document.querySelector<HTMLTextAreaElement>('.composer textarea')?.focus()
  }

  /** Ctrl+B (⌘B on a Mac) shows or hides the conversation list, as in an editor. */
  function toggleNavOnShortcut(event: KeyboardEvent) {
    const modifier = event.ctrlKey || event.metaKey
    if (!modifier || event.shiftKey || event.altKey || event.key.toLowerCase() !== 'b') return
    event.preventDefault()
    if (!event.repeat) toggleNav()
  }

  onMount(() => {
    refresh()
    void loadServe() // the app may be starting flm serve
    void loadKokoroServe() // whether replies can be read aloud
    void resumePull()
    void loadJobs() // pictures may be being made in the background
    void watchTrainings() // a pod may be rented, with notes to come
    // every 8 s, but not while a reply streams: FLM serves one request at a time
    const timer = setInterval(() => {
      if (!chat.busy) refresh()
    }, 8000)
    return () => clearInterval(timer)
  })
</script>

<svelte:window
  onfocus={() => {
    // another page, or the phone, may have changed any of these meanwhile
    void reloadSettings()
    void refreshConversations()
    void loadProjects()
    void loadBin()
  }}
  onpagehide={sendWritesLeaving}
  onkeydown={(event) => {
    void newChatOnShortcut(event)
    toggleNavOnShortcut(event)
  }}
  onkeydowncapture={(event) => {
    // on a phone, the drawer closes before the page's own Escape would stop a reply
    if (event.key !== 'Escape' || !viewport.narrow || !navOpen) return
    event.preventDefault()
    navOpen = false
  }}
/>
<svelte:document
  onvisibilitychange={() => {
    if (document.hidden) flushWrites()
    else void watchTrainings()
  }}
/>

<Sprite />
<ChatSwitcher />
<QuickOpen onsearch={searchMessages} />

<div
  class="app"
  data-nav={navOpen ? 'open' : 'closed'}
  data-chat={store.cur?.messages.length || shownQueue().length ? 'on' : 'off'}
  data-preview={preview.open && route.view === 'chat' ? 'open' : 'closed'}
  data-files={filesRailShown() ? 'open' : 'closed'}
  data-view={route.view}
  data-mode="text"
>
  <Rail />
  <Sidebar onclose={toggleNav} bind:this={sidebar} />
  <main class="main">
    <TopBar ontogglenav={toggleNav} />
    {#if saveErrors.size || store.error}
      <div class="store-notice notice" role="status">
        {#each saveErrors as [key, message] (key)}
          <span>{message}</span>
        {/each}
        {#if store.error}<span>{store.error}</span>{/if}
        <button class="sbtn" onclick={() => { flushWrites(); void refreshConversations() }}>Retry</button>
      </div>
    {/if}
    <section class="view" class:is-active={route.view === 'chat'}><Chat /></section>
    {#if route.view === 'files'}
      <section class="view is-active"><Files /></section>
    {/if}
    {#if route.view === 'prompts'}
      <section class="view is-active"><Prompts /></section>
    {/if}
    {#if route.view === 'skills'}
      <section class="view is-active"><Skills /></section>
    {/if}
    {#if route.view === 'documents'}
      <section class="view is-active"><Documents /></section>
    {/if}
    {#if route.view === 'models'}
      <section class="view is-active"><Models /></section>
    {/if}
    {#if route.view === 'monitor'}
      <section class="view is-active"><Monitor /></section>
    {/if}
    {#if route.view === 'settings'}
      <section class="view is-active"><Settings /></section>
    {/if}
  </main>
  <!-- the side panel's column: the chat's files, or a web page from a reply -->
  {#if filesRailShown()}
    <FilesRail />
  {:else}
    <PreviewPanel />
  {/if}
</div>

<style>
  /* the rail, the sidebar, the page and the preview panel; the sidebar and the panel slide in */
  .app {
    display: grid;
    grid-template-columns: var(--rail) 0 minmax(0, 1fr) 0;
    /* the height a phone shows, past its browser's bars and above its keyboard */
    height: 100vh;
    height: 100dvh;
    transition: grid-template-columns 240ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .app[data-nav='open'] {
    grid-template-columns: var(--rail) var(--nav-w) minmax(0, 1fr) 0;
  }
  .app[data-preview='open'] {
    grid-template-columns: var(--rail) 0 minmax(0, 1fr) minmax(420px, 46%);
  }
  .app[data-nav='open'][data-preview='open'] {
    grid-template-columns: var(--rail) var(--nav-w) minmax(0, 1fr) minmax(420px, 42%);
  }
  .app[data-files='open'] {
    grid-template-columns: var(--rail) 0 minmax(0, 1fr) var(--files-w);
  }
  .app[data-nav='open'][data-files='open'] {
    grid-template-columns: var(--rail) var(--nav-w) minmax(0, 1fr) var(--files-w);
  }
  @media (max-width: 900px) {
    .app[data-preview='open'] {
      grid-template-columns: var(--rail) 0 minmax(0, 1fr) 0;
    }
  }
  /* A phone's width (viewport.svelte.ts): the page takes all of it. The rail and the conversation
     list cover it together, as one drawer as wide as the page, from the page's button for them;
     the list's own button, Escape, or a choice in it closes it. The columns
     don't slide here: a window narrowed to this width with the list open would otherwise squeeze
     the page to almost nothing while the list's column shrank away. */
  @media (max-width: 700px) {
    .app,
    .app[data-nav='open'],
    .app[data-preview='open'],
    .app[data-nav='open'][data-preview='open'] {
      grid-template-columns: 0 0 minmax(0, 1fr) 0;
      transition: none;
    }
    .app :global(.rail),
    .app :global(.nav) {
      position: fixed;
      z-index: 41;
      top: 0;
      bottom: 0;
    }
    .app :global(.rail) {
      left: 0;
      width: var(--rail);
    }
    .app :global(.nav) {
      left: var(--rail);
      right: 0;
      border-right: 0;
    }
    .app:not([data-nav='open']) :global(.rail),
    .app:not([data-nav='open']) :global(.nav) {
      visibility: hidden;
    }
    /* out of the grid, the rail and the list leave their columns empty: the page and the panel
       keep theirs */
    .main {
      grid-column: 3;
    }
    .app :global(.artifact-panel) {
      grid-column: 4;
    }
  }
  .main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    position: relative;
  }
  .view {
    display: none;
    flex: 1;
    min-height: 0;
    flex-direction: column;
  }
  .view.is-active {
    display: flex;
  }
  .store-notice {
    margin: 0.5rem 1rem;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
