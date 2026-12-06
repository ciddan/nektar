<script lang="ts">
  import { mascotAct } from './mascot/mascot'
  import { chat } from './chat.svelte'
  import { deleteConv, newConv, openConv, refreshConversations, shownConversations, store, type ConvSummary } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { go } from './router.svelte'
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
    if (chat.busy) return
    void openConv(c.id)
    go('chat')
  }

  function remove(e: Event, c: ConvSummary) {
    e.stopPropagation()
    if (!chat.busy) deleteConv(c.id)
  }

  function startNew() {
    if (chat.busy) return
    newConv()
    go('chat')
    mascotAct('flap')
  }
</script>

<aside class="nav" aria-label="Conversations">
  <div class="nav__top">
    <span class="nav__brand">nektar</span>
    <button class="btn-icon" title="Close" onclick={onclose}><Icon name="panel" /></button>
  </div>
  <div class="nav__scroll">
    <button class="nav-new" onclick={startNew}><Icon name="plus-c" />New chat</button>
    <label class="navsearch">
      <Icon name="search" size="sm" />
      <input placeholder="Search conversations" bind:value={query} />
    </label>
    <div>
      {#each list as c, i (c.id)}
        {#if i === 0 || group(c.updated) !== group(list[i - 1]!.updated)}
          <div class="navlabel">{group(c.updated)}</div>
        {/if}
        <div
          class="navsession"
          class:is-current={c.id === store.cur?.id}
          role="button"
          tabindex="0"
          onclick={() => open(c)}
          onkeydown={(e) => e.key === 'Enter' && open(c)}
        >
          <span>{c.title}</span>
          <small>{when(c)}</small>
          {#if c.id !== store.cur?.id || store.cur.messages.length || store.convs.some((entry) => entry.id === c.id)}
            <button class="convdel" title="Delete" onclick={(e) => remove(e, c)}>×</button>
          {/if}
        </div>
      {:else}
        <div class="navlabel">No conversations</div>
      {/each}
    </div>
  </div>
  <div class="nav__foot">
    <button
      class="navitem"
      onclick={() => (settings.theme = settings.theme === 'dark' ? 'light' : 'dark')}
    >
      <Icon name={settings.theme === 'dark' ? 'sun' : 'moon'} />
      <span class="navitem__text">{settings.theme === 'dark' ? 'Light theme' : 'Dark theme'}</span>
    </button>
  </div>
</aside>
