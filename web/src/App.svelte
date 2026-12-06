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
  import Settings from './views/Settings.svelte'

  let navOpen = $state(false)
  const toggleNav = () => (navOpen = !navOpen)

  if (!store.cur) newConv()

  // a page belongs to its conversation: another one closes the panel
  $effect(() => {
    void store.cur?.id
    closePreview()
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
  .store-notice {
    margin: 0.5rem 1rem;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
