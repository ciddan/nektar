<script lang="ts">
  // Finding text in the open chat: Ctrl+F (⌘F on a Mac), or the phone's button in the top bar.
  // It finds what the messages show as their text (find-in-chat.ts), those not drawn yet
  // included, goes to each match in turn, drawing its message first, and highlights the matches
  // on screen without changing the page (the CSS Custom Highlight API: base.css's
  // ::highlight(find)). Enter goes to the next, Shift+Enter to the one before, as do F3 and
  // Ctrl+G; Escape closes it.
  import { tick, untrack } from 'svelte'
  import { onMac } from './chat-switch.svelte'
  import { store } from './convs.svelte'
  import { findBar, openFindBar } from './find-bar.svelte'
  import { findIn, rangesIn, type Match } from './find-in-chat'
  import Icon from './Icon.svelte'
  import { openAround } from './reveal'
  import { route } from './router.svelte'
  import { drawMessage, threadWindow } from './thread-window.svelte'
  import { viewport } from './viewport.svelte'

  /** the box the thread scrolls in (Chat.svelte's) */
  let { stage }: { stage: HTMLElement | undefined } = $props()

  let input: HTMLInputElement | undefined = $state()
  /** what is typed, and what is searched for: the same, once typing pauses */
  let typed = $state('')
  let query = $state('')
  /** the match gone to */
  let current = $state<Match | null>(null)
  /** what had the focus before the bar, for it to go back to */
  let before: HTMLElement | null = null
  /** the query the match gone to is of */
  let searched: string | null = null

  const messages = $derived(store.cur?.messages ?? [])
  const found = $derived(findBar.open ? findIn(messages, query) : [])
  const same = (a: Match | null, b: Match) => a?.id === b.id && a.k === b.k
  const index = $derived(found.findIndex((m) => same(current, m)))
  const counted = $derived(
    !query.trim()
      ? ''
      : !found.length
        ? 'No matches'
        : index < 0
          ? `${found.length} ${found.length === 1 ? 'match' : 'matches'}`
          : `${index + 1} of ${found.length}`,
  )

  const canFind = () => route.view === 'chat' && !!store.cur?.messages.length

  // Asked for: the caret in it, with what was typed selected, to be typed over.
  $effect(() => {
    void findBar.asked
    if (!findBar.open) return
    untrack(() => {
      const focused = document.activeElement
      if (focused !== input && focused instanceof HTMLElement) before = focused
      void tick().then(() => input?.select())
    })
  })

  /** Closes the bar; the focus goes back where it was, if it was in the bar. */
  function close() {
    const inBar = !!input?.closest('.find')?.contains(document.activeElement)
    findBar.open = false
    unpaint()
    current = null
    searched = null
    if (inBar) before?.focus()
    before = null
  }

  // It belongs to its chat, and to the chat view.
  let shownFor: string | undefined
  $effect(() => {
    const conv = store.cur?.id
    const inChat = route.view === 'chat'
    untrack(() => {
      if (findBar.open && (conv !== shownFor || !inChat)) close()
      shownFor = conv
    })
  })

  // What is typed is searched for once typing pauses, a long chat being read for each search.
  $effect(() => {
    const text = typed
    const timer = setTimeout(() => (query = text), 120)
    return () => clearTimeout(timer)
  })

  // A new query goes to its first match from where the reader is: the message of the match gone
  // to, or the first message on screen. The matches changing otherwise (a reply being written)
  // keep the one gone to, or the next after it.
  $effect(() => {
    const list = found
    untrack(() => {
      const order = new Map(messages.map((m, i) => [m.id, i]))
      const after = (from: number) => list.find((m) => (order.get(m.id) ?? -1) >= from) ?? list[0]
      if (query !== searched) {
        searched = findBar.open ? query : null
        const from = current && order.has(current.id) ? order.get(current.id)! : firstOnScreen()
        current = after(from) ?? null
        if (current) void show(current)
      } else if (current && !list.some((m) => same(current, m))) {
        current = after(order.get(current.id) ?? 0) ?? null
      }
      paint()
    })
  })

  /** Where the first message on screen is in the chat. */
  function firstOnScreen(): number {
    if (!stage) return 0
    const top = stage.getBoundingClientRect().top
    const onScreen = [...stage.querySelectorAll('.thread [id^="msg-"]')].find(
      (el) => el.getBoundingClientRect().bottom > top,
    )
    return Math.max(0, messages.findIndex((m) => onScreen?.id === 'msg-' + m.id))
  }

  /** Goes to the next match (1) or the one before (-1), round from the last to the first. */
  function step(by: 1 | -1) {
    if (!found.length) return
    const at = index < 0 ? (by > 0 ? -1 : 0) : index
    current = found[(at + by + found.length) % found.length]!
    void show(current)
    paint()
  }

  const nextFrame = () => new Promise((done) => requestAnimationFrame(done))
  /** counts each go, so that one overtaken by the next doesn't scroll */
  let going = 0

  /** Goes to `match`: its message drawn, and any closed work panel around it opened. */
  async function show(match: Match) {
    const go = ++going
    const wasDrawn = !!document.getElementById('msg-' + match.id)
    threadWindow.letGo()
    const el = await drawMessage(match.id)
    if (!el || go !== going || !stage) return
    const rangeOf = () => {
      const ranges = rangesIn(el, query)
      return ranges[Math.min(match.k, ranges.length - 1)]
    }
    let range = rangeOf()
    const opened = !!range && openAround(range.startContainer.parentElement ?? el)
    // the thread keeps what is on screen in place in the frame after it changes
    // (follow-end.svelte.ts): the scroll waits for that, so that it isn't undone
    if (!wasDrawn || opened) {
      await nextFrame()
      await nextFrame()
      if (go !== going) return
      range = rangeOf()
    }
    const smooth = wasDrawn && !matchMedia('(prefers-reduced-motion: reduce)').matches
    if (range) scrollTo(range, smooth)
    else el.scrollIntoView({ block: 'center', behavior: smooth ? 'smooth' : 'auto' })
    paint()
  }

  /** Brings a match into sight: across a code block or a table that scrolls sideways, and up or
   * down to the middle of the thread unless it shows already, clear of the bar. */
  function scrollTo(range: Range, smooth: boolean) {
    if (!stage) return
    const wide = range.startContainer.parentElement?.closest('pre, .tablewrap')
    if (wide) {
      const at = range.getBoundingClientRect()
      const frame = wide.getBoundingClientRect()
      if (at.left < frame.left || at.right > frame.right)
        wide.scrollLeft += at.left - frame.left - frame.width / 3
    }
    const at = range.getBoundingClientRect()
    const box = stage.getBoundingClientRect()
    const clear = 64
    if (at.top >= box.top + clear && at.bottom <= box.bottom - clear) return
    const top = stage.scrollTop + at.top - box.top - (stage.clientHeight - at.height) / 2
    stage.scrollTo({ top, behavior: smooth ? 'smooth' : 'auto' })
  }

  /** The matches drawn, and the one gone to, as the browser highlights them without changing
   * the page. Each is registered once, empty, and then emptied and filled again: WebKitGTK
   * repaints a highlight's ranges as they are added to it or taken from it, but not a highlight
   * set in the registry or taken out of it, whose old matches stayed on screen. */
  const highlights =
    typeof CSS !== 'undefined' && 'highlights' in CSS
      ? { all: new Highlight(), now: new Highlight() }
      : null
  if (highlights) {
    CSS.highlights.set('find', highlights.all)
    CSS.highlights.set('find-current', highlights.now)
  }

  /** Takes every highlight away. */
  function unpaint() {
    highlights?.all.clear()
    highlights?.now.clear()
  }

  /** Highlights the matches drawn, the one gone to apart; none once the bar is closed. */
  function paint() {
    unpaint()
    if (!highlights || !findBar.open || !query.trim() || !stage) return
    const { all, now } = highlights
    for (const el of stage.querySelectorAll('.thread [id^="msg-"]')) {
      const id = el.id.slice('msg-'.length)
      rangesIn(el, query).forEach((range, k) => (same(current, { id, k }) ? now : all).add(range))
    }
  }

  // While it is open, what is drawn changing (messages drawn and gone, a reply being written)
  // is highlighted again, once a frame at most.
  $effect(() => {
    if (!findBar.open || !stage) return
    let frame = 0
    const observer = new MutationObserver(() => {
      frame ||= requestAnimationFrame(() => {
        frame = 0
        paint()
      })
    })
    observer.observe(stage, { childList: true, subtree: true, characterData: true })
    // the bar closed: Svelte runs this with the state as it was, open, so it doesn't paint
    return () => {
      observer.disconnect()
      cancelAnimationFrame(frame)
      unpaint()
    }
  })

  function onwindowkey(e: KeyboardEvent) {
    const held = (onMac ? e.metaKey : e.ctrlKey) && !e.altKey
    const key = e.key.toLowerCase()
    if (held && !e.shiftKey && key === 'f' && canFind()) {
      e.preventDefault()
      openFindBar()
    } else if (findBar.open && (e.key === 'F3' || (held && key === 'g'))) {
      e.preventDefault()
      step(e.shiftKey ? -1 : 1)
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault()
      // what is typed is searched for at once, if it wasn't yet
      if (typed !== query) query = typed
      else step(e.shiftKey ? -1 : 1)
    } else if (e.key === 'Escape') {
      // the chat's own Escape would stop a reply being written
      e.preventDefault()
      close()
    }
  }
</script>

<svelte:window onkeydown={onwindowkey} />

{#if findBar.open}
  <div class="find" class:find--phone={viewport.narrow} role="search">
    <Icon name="search" size="sm" />
    <input
      bind:this={input}
      bind:value={typed}
      {onkeydown}
      aria-label="Find in this chat"
      placeholder="Find in this chat"
      autocomplete="off"
      spellcheck="false"
      enterkeyhint="search"
    />
    <span class="find__count" aria-live="polite">{counted}</span>
    <button
      class="btn-icon"
      aria-label="Previous match"
      title="Previous match (Shift+Enter)"
      disabled={!found.length}
      onclick={() => step(-1)}><Icon name="up" size="sm" /></button
    >
    <button
      class="btn-icon find__next"
      aria-label="Next match"
      title="Next match (Enter)"
      disabled={!found.length}
      onclick={() => step(1)}><Icon name="up" size="sm" /></button
    >
    <button class="btn-icon" aria-label="Close" title="Close (Escape)" onclick={close}
      ><Icon name="x" size="sm" /></button
    >
  </div>
{/if}

<style>
  /* over the top of the thread, at its right; across it on a phone */
  .find {
    position: absolute;
    top: 10px;
    right: 18px;
    z-index: 6;
    width: min(400px, calc(100% - 36px));
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px 4px 4px 12px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
    box-shadow: var(--sh-bar);
    color: var(--ink-muted);
  }
  .find--phone {
    top: 8px;
    right: 8px;
    left: 8px;
    width: auto;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 32px;
    margin-left: 6px;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-size: 14px;
  }
  /* a phone zooms into a field whose text is smaller than this */
  .find--phone input {
    font-size: 16px;
  }
  .find__count {
    flex: none;
    padding: 0 6px;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .btn-icon {
    flex: none;
    width: 32px;
    height: 32px;
  }
  .find--phone .btn-icon {
    width: 38px;
    height: 38px;
  }
  .btn-icon:disabled {
    opacity: 0.4;
    cursor: default;
    background: transparent;
  }
  /* Icon.svelte's arrow, turned to point down */
  .find__next :global(svg) {
    transform: rotate(180deg);
  }
</style>
