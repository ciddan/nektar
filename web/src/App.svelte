<script lang="ts">
  import { onMount } from 'svelte'
  import { chat } from './lib/chat.svelte'
  import { newConv, refreshConversations, store } from './lib/convs.svelte'
  import { refresh } from './lib/engine.svelte'
  import { loadServe } from './lib/flm-serve.svelte'
  import { resumePull } from './lib/model-library.svelte'
  import Rail from './lib/Rail.svelte'
  import PreviewPanel from './lib/PreviewPanel.svelte'
  import { closePreview, preview } from './lib/preview.svelte'
  import { route } from './lib/router.svelte'
  import { flushWrites, saveErrors } from './lib/store-writes.svelte'
  import Sidebar from './lib/Sidebar.svelte'
  import Sprite from './lib/Sprite.svelte'
  import TopBar from './lib/TopBar.svelte'
  import Chat from './views/Chat.svelte'
  import Models from './views/Models.svelte'
  import Monitor from './views/Monitor.svelte'
  import Prompts from './views/Prompts.svelte'
  import Skills from './views/Skills.svelte'
  import Settings from './views/Settings.svelte'

  let navOpen = $state(false)
  const toggleNav = () => (navOpen = !navOpen)

  /** A phone's width: the conversation list covers the page instead of pushing it aside. */
  const NARROW = '(max-width: 700px)'
  let narrow = $state(matchMedia(NARROW).matches)

  // there, choosing a conversation or another view closes the list
  $effect(() => {
    void store.cur?.id
    void route.view
    if (narrow) navOpen = false
  })

  if (!store.cur) newConv()

  // a page belongs to its conversation: another one closes the panel
  $effect(() => {
    void store.cur?.id
    closePreview()
  })

  onMount(() => {
    const query = matchMedia(NARROW)
    const follow = () => (narrow = query.matches)
    query.addEventListener('change', follow)
    return () => query.removeEventListener('change', follow)
  })

  onMount(() => {
    refresh()
    void loadServe() // the app may be starting flm serve
    void resumePull()
    // every 8 s, but not while a reply streams: FLM serves one request at a time
    const timer = setInterval(() => {
      if (!chat.busy) refresh()
    }, 8000)
    return () => clearInterval(timer)
  })
</script>

<svelte:window
  onfocus={() => void refreshConversations()}
  onpagehide={flushWrites}
/>
<svelte:document onvisibilitychange={() => document.hidden && flushWrites()} />

<Sprite />

<div
  class="app"
  data-nav={navOpen ? 'open' : 'closed'}
  data-chat={store.cur?.messages.length ? 'on' : 'off'}
  data-preview={preview.open && route.view === 'chat' ? 'open' : 'closed'}
  data-view={route.view}
  data-mode="text"
>
  <Rail />
  <Sidebar onclose={toggleNav} />
  {#if narrow && navOpen}
    <button class="nav-backdrop" aria-label="Close the conversations" onclick={toggleNav}></button>
  {/if}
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
    {#if route.view === 'prompts'}
      <section class="view is-active"><Prompts /></section>
    {/if}
    {#if route.view === 'skills'}
      <section class="view is-active"><Skills /></section>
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
  <PreviewPanel />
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
  @media (max-width: 900px) {
    .app[data-preview='open'] {
      grid-template-columns: var(--rail) 0 minmax(0, 1fr) 0;
    }
  }
  /* A phone's width (NARROW): the page takes all of it. The rail and the conversation list
     slide in together over it, as one drawer, from the page's button for them. */
  @media (max-width: 700px) {
    .app,
    .app[data-nav='open'],
    .app[data-preview='open'],
    .app[data-nav='open'][data-preview='open'] {
      grid-template-columns: 0 0 minmax(0, 1fr) 0;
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
      width: min(var(--nav-w), calc(100vw - var(--rail) - 48px));
      border-right: 1px solid var(--line);
      box-shadow: var(--sh-pop);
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
  .nav-backdrop {
    position: fixed;
    z-index: 40;
    inset: 0;
    border: 0;
    background: rgb(0 0 0 / 45%);
    cursor: pointer;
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
