<script lang="ts">
  // Ctrl+Tab's switcher, as an editor's tab switcher: holding Ctrl, Tab shows the chats last
  // viewed with the one before this highlighted; each Tab moves down and Shift+Tab up, and
  // letting go of Ctrl opens the highlighted chat. A quick tap goes straight back to the chat
  // before. Browsers keep Ctrl+Tab for their own tabs, so Ctrl and the key above Tab (` or §)
  // does the same everywhere. Escape closes it and stays; a click opens a chat. Not on a
  // phone's width, where there is no Ctrl to hold.
  import { openConv, store } from './convs.svelte'
  import type { ConvSummary } from './conv-types'
  import { loadListedChats, recentChats } from './chat-switch.svelte'
  import { startAt, step } from './recent-chats'
  import { go } from './router.svelte'
  import SwitchRow from './SwitchRow.svelte'
  import { viewport } from './viewport.svelte'

  /** the chats listed while it is shown, as they were when it opened */
  let chats = $state<ConvSummary[]>([])
  let shown = $state(false)
  let active = $state(0)
  let list = $state<HTMLElement>()
  /** the list is being made, after the first Tab: Ctrl let go meanwhile is a quick tap */
  let opening = false
  let letGo = false

  // the highlighted row stays in sight as the keys move it
  $effect(() => {
    list?.querySelector(`#switch-${active}`)?.scrollIntoView({ block: 'nearest' })
  })

  /** Ctrl+Tab, or Ctrl and the key above Tab (` on most keyboards, § on a Nordic one). */
  const switchKey = (e: KeyboardEvent) =>
    e.ctrlKey && !e.altKey && !e.metaKey && (e.key === 'Tab' || e.code === 'Backquote')

  async function begin(backwards: boolean) {
    opening = true
    letGo = false
    await loadListedChats()
    opening = false
    const recent = recentChats()
    const openId = store.cur?.id ?? null
    // nothing to switch to: only the open chat, or none
    if (!recent.some((c) => c.id !== openId)) return
    const start = startAt(recent, openId, backwards)
    if (letGo) {
      choose(recent[start])
      return
    }
    chats = recent
    active = start
    shown = true
  }

  function close() {
    shown = false
    chats = []
  }

  function choose(c: ConvSummary | undefined) {
    close()
    if (!c) return
    void openConv(c.id)
    go('chat')
  }

  function onkeydown(e: KeyboardEvent) {
    if (viewport.narrow) return
    if (switchKey(e)) {
      e.preventDefault()
      e.stopPropagation()
      if (shown) active = step(active, e.shiftKey ? -1 : 1, chats.length)
      else if (!opening && !e.repeat) void begin(e.shiftKey)
      return
    }
    if (!shown) return
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      close()
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      active = step(active, e.key === 'ArrowDown' ? 1 : -1, chats.length)
    } else if (e.key === 'Enter') {
      e.preventDefault()
      e.stopPropagation()
      choose(chats[active])
    }
  }

  /** Letting go of Ctrl opens the highlighted chat. */
  function onkeyup(e: KeyboardEvent) {
    if (e.key !== 'Control' && e.ctrlKey) return
    if (shown) choose(chats[active])
    else if (opening) letGo = true
  }
</script>

<svelte:window onkeydowncapture={onkeydown} onkeyupcapture={onkeyup} onblur={close} />

{#if shown}
  <div class="switcher" role="dialog" aria-label="Recent chats">
    <div class="switcher__head">
      Recent chats<span class="switcher__gap"></span>last viewed first
    </div>
    <div class="switcher__list" role="listbox" aria-label="Recent chats" bind:this={list}>
      {#each chats as c, i (c.id)}
        <div
          id="switch-{i}"
          class="switcher__row"
          role="option"
          tabindex="-1"
          aria-selected={i === active}
          onmousedown={(e) => e.preventDefault()}
          onmousemove={() => (active = i)}
          onclick={() => choose(c)}
          onkeydown={() => {}}
        >
          <SwitchRow {c} />
        </div>
      {/each}
    </div>
    <div class="switcher__foot">
      <span><kbd>Tab</kbd> next</span>
      <span><kbd>Shift</kbd><kbd>Tab</kbd> back</span>
      <span>let go of <kbd>Ctrl</kbd> to open</span>
      <span><kbd>Esc</kbd> stay here</span>
    </div>
  </div>
{/if}

<style>
  .switcher {
    position: fixed;
    z-index: 60;
    top: 16vh;
    left: 50%;
    width: min(500px, calc(100vw - 32px));
    transform: translateX(-50%);
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
    box-shadow: var(--sh-pop);
  }
  .switcher__head {
    display: flex;
    padding: 10px 16px 4px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  .switcher__gap {
    flex: 1;
  }
  .switcher__list {
    max-height: min(420px, 60vh);
    overflow-y: auto;
    padding: 2px 6px 6px;
  }
  .switcher__row {
    display: flex;
    align-items: center;
    height: 40px;
    padding: 0 10px;
    border-radius: 9px;
    font-size: 14px;
    color: var(--ink-soft);
    cursor: pointer;
  }
  .switcher__row[aria-selected='true'] {
    background: var(--accent-tint);
    color: var(--ink);
  }
  .switcher__row[aria-selected='true'] :global(.switchrow__icon) {
    color: var(--accent-text);
  }
  .switcher__foot {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
    padding: 8px 16px;
    border-top: 1px solid var(--line-soft);
    font-size: 12px;
    color: var(--ink-muted);
  }
</style>
