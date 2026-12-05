<script lang="ts">
  import { onMount } from 'svelte'
  import { chat } from './lib/chat.svelte'
  import { newConv, store } from './lib/convs.svelte'
  import { refresh } from './lib/engine.svelte'
  import Rail from './lib/Rail.svelte'
  import { route } from './lib/router.svelte'
  import Sidebar from './lib/Sidebar.svelte'
  import Sprite from './lib/Sprite.svelte'
  import TopBar from './lib/TopBar.svelte'
  import Chat from './views/Chat.svelte'
  import Monitor from './views/Monitor.svelte'
  import Settings from './views/Settings.svelte'

  let navOpen = $state(false)
  const toggleNav = () => (navOpen = !navOpen)

  if (!store.cur) newConv()

  onMount(() => {
    refresh()
    // every 8 s, but not while a reply streams: FLM serves one request at a time
    const timer = setInterval(() => {
      if (!chat.busy) refresh()
    }, 8000)
    return () => clearInterval(timer)
  })
</script>

<Sprite />

<div
  class="app"
  data-nav={navOpen ? 'open' : 'closed'}
  data-chat={store.cur?.messages.length ? 'on' : 'off'}
  data-preview="closed"
  data-view={route.view}
  data-mode="text"
>
  <Rail />
  <Sidebar onclose={toggleNav} />
  <main class="main">
    <TopBar ontogglenav={toggleNav} />
    <section class="view" class:is-active={route.view === 'chat'}><Chat /></section>
    {#if route.view === 'monitor'}
      <section class="view is-active"><Monitor /></section>
    {/if}
    {#if route.view === 'settings'}
      <section class="view is-active"><Settings /></section>
    {/if}
  </main>
</div>
