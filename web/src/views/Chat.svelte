<script lang="ts">
  // A conversation: the thread of its messages, which follows the reply being written, over the
  // message box. A new chat shows the model and prompt pickers in the thread's place.
  import AssistantMessage from '../lib/AssistantMessage.svelte'
  import { joinTurn, stop } from '../lib/chat.svelte'
  import { answeringHere, chat } from '../lib/turn-state.svelte'
  import { NEAR_END, type Reader } from '../lib/chat-catch-up'
  import { arrival, catchUpOpenChat } from '../lib/chat-catch-up.svelte'
  import Composer from '../lib/Composer.svelte'
  import { store } from '../lib/convs.svelte'
  import { siblingsByParent } from '../lib/conv-tree'
  import type { Msg } from '../lib/conv-types'
  import { dismissable } from '../lib/dismissable'
  import { modelName } from '../lib/engine.svelte'
  import FindBar from '../lib/FindBar.svelte'
  import ForkDialog from '../lib/ForkDialog.svelte'
  import Icon from '../lib/Icon.svelte'
  import Lightbox from '../lib/Lightbox.svelte'
  import PictureNote from '../lib/PictureNote.svelte'
  import ModelMenu from '../lib/ModelMenu.svelte'
  import PromptPicker from '../lib/PromptPicker.svelte'
  import QueuedMessages from '../lib/QueuedMessages.svelte'
  import { loadQueue, queue } from '../lib/queue.svelte'
  import { watchQueue } from '../lib/queue-watch.svelte'
  import { settings } from '../lib/settings.svelte'
  import SummaryDivider from '../lib/SummaryDivider.svelte'
  import TrainingNote from '../lib/TrainingNote.svelte'
  import UserMessage from '../lib/UserMessage.svelte'
  import { FollowEnd } from '../lib/follow-end.svelte'
  import { nextStep, threadWindow, type Placed } from '../lib/thread-window.svelte'
  import { tick, untrack } from 'svelte'

  let pickerOpen = $state(false)
  let stage: HTMLDivElement | undefined = $state()
  let threadBox: HTMLDivElement | undefined = $state()
  let forkDialog: ForkDialog | undefined = $state()

  const messages = $derived(store.cur?.messages ?? [])
  /** the messages beside each other, as branches, by the message they follow */
  const siblings = $derived(store.cur ? siblingsByParent(store.cur) : new Map<string, Msg[]>())
  const siblingsOf = (m: Msg) => siblings.get(m.parent ?? '') ?? [m]

  // Only a run of the messages is drawn, those near what is on screen (thread-window.svelte.ts):
  // the newest when the chat opens, older ones as the reader scrolls up.
  const drawnRange = $derived(threadWindow.range(store.cur?.id, messages.length))
  const drawn = $derived(messages.slice(drawnRange[0], drawnRange[1]))
  /** the newest message is drawn, and whatever comes after it will be */
  const atEnd = $derived(threadWindow.atEnd(store.cur?.id, messages.length))
  /** the question whose text is being edited, in place */
  let editing = $state<string | null>(null)
  /** the pictures shown large: a message's, from the one clicked */
  let enlarged = $state<{ images: string[]; index: number } | null>(null)

  // A conversation opened while the server writes its reply (this page reloaded, or another
  // started it) shows the reply being written, and what is queued after it.
  $effect(() => {
    const conv = store.cur
    untrack(() => {
      void loadQueue(conv?.id)
      if (conv) void joinTurn(conv)
    })
  })

  watchQueue()

  // A queued edit taken back to change opens its question's box again, with the queued text.
  $effect(() => {
    const id = queue.reopen?.id
    if (id && messages.some((m) => m.id === id)) editing = id
  })

  // The thread follows its end as it grows only while the reader leaves it there: scrolling away
  // lets go at once, and coming back to the end, or the button to it, takes it again.
  // While the newest messages aren't drawn, the thread's end isn't the chat's, and it doesn't
  // follow. What the reader reads stays in place as messages are drawn above it.
  const thread = new FollowEnd({
    keys: true,
    canFollow: () => untrack(() => atEnd),
    anchors: () => threadBox?.children ?? [],
  })
  // a jump to an older message (thread-window.svelte.ts) leaves the end
  threadWindow.letGo = () => thread.letGo()

  // Near the top or the bottom of what is drawn, more is drawn; far off screen, it goes. Checked
  // once a frame at most, as the thread scrolls or what it draws changes.
  let checking = 0
  function check() {
    if (checking) return
    checking = requestAnimationFrame(() => {
      checking = 0
      drawMore()
    })
  }
  $effect(() => {
    void drawnRange
    check()
    return () => {
      cancelAnimationFrame(checking)
      checking = 0
    }
  })

  /** a reply the user steered before it had written or done anything: nothing to show, unless it
   * has versions to switch between */
  const steeredAtOnce = (m: Msg) =>
    m.finish === 'steered' &&
    !m.content.trim() &&
    !m.reasoning &&
    !m.steps?.length &&
    siblingsOf(m).length < 2

  /** the newest message is a reply, and what follows it is shown in the room it keeps */
  const endsInReply = $derived.by(() => {
    const newest = messages.at(-1)
    return !!newest && !newest.event && newest.role !== 'user' && !steeredAtOnce(newest)
  })

  /** where a drawn message is in the thread: a reply's room under its question included */
  function placeOf(m: Msg, top: number): Placed | null {
    const found = document.getElementById('msg-' + m.id)
    const at = found?.parentElement?.classList.contains('reply') ? found.parentElement : found
    if (!at) return null
    const place = at.getBoundingClientRect()
    return { top: place.top - top, bottom: place.bottom - top }
  }

  function drawMore() {
    const conv = store.cur
    if (!stage || !conv || store.loading) return
    const total = messages.length
    const [start] = drawnRange
    const top = stage.getBoundingClientRect().top - stage.scrollTop
    const places: Placed[] = []
    for (const m of drawn) {
      if (steeredAtOnce(m)) {
        const above = places.at(-1)?.bottom ?? 0
        places.push({ top: above, bottom: above })
        continue
      }
      const place = placeOf(m, top)
      if (!place) return
      places.push(place)
    }
    const view = { top: stage.scrollTop, height: stage.clientHeight, total: stage.scrollHeight }
    const step = nextStep(view, places, { older: start > 0, newer: !atEnd })
    if (step === 'older') threadWindow.older()
    else if (step === 'newer') threadWindow.newer(total)
    else if (step) {
      if ('dropFirst' in step) threadWindow.dropFirst(step.dropFirst)
      else threadWindow.dropLast(step.dropLast, total)
    }
  }

  // A question asked goes to the top of the thread, and its reply is written under it while the
  // thread stays still: the reader reads the reply from its start, at their own pace. The reply
  // takes at least the room left under the question, so that the question can stay at the top.
  // What follows the reply, such as a queued message, is in that room too: right under the reply,
  // in sight, and the thread stays still as it comes and goes.
  /** the reply that keeps room under its question, and how much */
  let room = $state<{ reply: string; px: number } | null>(null)
  /** the conversation shown, and its newest question when it was opened or last pinned */
  let seen: { conv: string | undefined; asked: string | undefined } = { conv: undefined, asked: undefined }
  $effect(() => {
    const conv = store.cur?.id
    const asked = messages.findLast((m) => m.role === 'user' && !m.event)
    const reply = messages.at(-1)
    untrack(() => {
      if (conv !== seen.conv) {
        // a conversation opened: it starts at its end, and pins nothing it had
        seen = { conv, asked: asked?.id }
        enlarged = null
        editing = null
        room = null
        threadWindow.showEnd(conv, messages.length)
        void tick().then(() => thread.toEnd())
        return
      }
      // caught up from the server while the reader is elsewhere in the thread: it is drawn at
      // the end, and what they read stays in place
      if (arrival.still) {
        seen.asked = asked?.id
        thread.letGo()
        return
      }
      if (!asked || asked.id === seen.asked) return
      if (reply?.role !== 'assistant' || reply.parent !== asked.id) return
      seen.asked = asked.id
      // asked while reading older messages: the newest are drawn again, the question with them
      if (!threadWindow.atEnd(conv, messages.length)) threadWindow.showEnd(conv, messages.length)
      // no following in the meantime: the question goes to the top
      thread.letGo()
      void pin(asked.id, reply.id)
    })
  })

  /** the space kept above a question at the top, as the thread's own top */
  const PIN_GAP = 18

  async function pin(asked: string, reply: string) {
    room = null
    await tick()
    const question = document.getElementById('msg-' + asked)
    const answer = document.getElementById('msg-' + reply)?.parentElement
    if (!stage || !question || !answer?.parentElement) return
    const inThread = (el: HTMLElement) =>
      el.getBoundingClientRect().top - stage!.getBoundingClientRect().top + stage!.scrollTop
    // a question taller than half the page leaves its end in sight, above the reply
    const top = Math.max(0, inThread(question) - PIN_GAP, inThread(answer) - stage.clientHeight / 2)
    // the reply's room reaches the page's bottom, whatever comes and goes in it
    const below = parseFloat(getComputedStyle(answer.parentElement).paddingBottom)
    const px = top + stage.clientHeight - inThread(answer) - below
    if (px > 0) room = { reply, px }
    await tick()
    thread.scrollTo(top)
  }

  /** To the newest message, drawing it first if the reader went back to older ones. */
  async function toEnd() {
    if (!atEnd) {
      threadWindow.showEnd(store.cur?.id, messages.length)
      await tick()
    }
    thread.toEnd()
  }

  // The page back in front: what another page added to the open chat meanwhile is shown, so that
  // the next question follows the chat's real end (chat-catch-up.svelte.ts).
  const reader = (): Reader => ({ editing: editing !== null, atEnd, fromEnd: thread.fromEnd })
  const catchUpOnReturn = () => void catchUpOpenChat(reader)

  /** Escape stops the reply, unless it closes something: a picture shown large, a menu, the
   * title being edited. Each of those marks its Escape as handled, a menu through
   * dismissable.ts. */
  function stopOnEscape(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented) return
    if (answeringHere()) stop()
  }
</script>

<svelte:window onkeydown={stopOnEscape} onfocus={catchUpOnReturn} />
<svelte:document
  onvisibilitychange={() => {
    if (!document.hidden) catchUpOnReturn()
  }}
/>

<!-- what follows the newest message, shown with it when it is drawn -->
{#snippet following()}
  <QueuedMessages />
  {#if answeringHere() && !chat.replying}
    <p class="status-line" role="status">
      <span class="dots"><i></i><i></i><i></i></span>Summarizing the earlier messages
    </p>
  {:else if chat.compactFailed?.conv === store.cur?.id}
    <p class="notice" role="alert">Couldn't summarize the earlier messages: {chat.compactFailed?.message}</p>
  {/if}
{/snippet}

<!-- the thread, with the find bar over it -->
<div class="thread-box">
  <FindBar {stage} />
  <div class="stage" bind:this={stage} {@attach thread.attach} onscroll={check}>
    <div class="empty">
      <div class="pickers">
        <div class="picker">
          <button
            class="picker__btn"
            use:dismissable={{ open: pickerOpen, close: () => (pickerOpen = false) }}
            onclick={() => (pickerOpen = !pickerOpen)}
          >
            <Icon name="chip" /><span>{settings.model ? modelName(settings.model) : 'Choose a model'}</span><Icon
              name="chev"
              size="sm"
            />
          </button>
          <ModelMenu open={pickerOpen} onpick={() => (pickerOpen = false)} />
        </div>
        <PromptPicker />
      </div>
    </div>
    <div class="thread" aria-busy={store.loading} bind:this={threadBox}>
      {#if store.loading}<p role="status">Loading conversation…</p>{/if}
      {#each drawn as m, k (m.id)}
        {@const i = drawnRange[0] + k}
        {#if m.summary}<SummaryDivider summary={m.summary} />{/if}
        {#if m.event === 'training'}
          <TrainingNote note={m} asked={messages.find((n) => n.id === m.about)} />
        {:else if m.event}
          <PictureNote
            note={m}
            asked={messages.find((n) => n.id === m.about)}
            onenlarge={(images, index) => (enlarged = { images, index })}
          />
        {:else if m.role === 'user'}
          <UserMessage
            msg={m}
            siblings={siblingsOf(m)}
            editing={editing === m.id}
            onedit={(on) => (editing = on ? m.id : null)}
            onfork={() => forkDialog?.open(m)}
            onenlarge={(index) => (enlarged = { images: m.images ?? [], index })}
          />
        {:else if !steeredAtOnce(m)}
          <div class="reply" style:min-height={room?.reply === m.id ? `${room.px}px` : null}>
            <AssistantMessage
              msg={m}
              last={i === messages.length - 1}
              streaming={answeringHere() && chat.replying && i === messages.length - 1}
              siblings={siblingsOf(m)}
              onfork={() => forkDialog?.open(m)}
            />
            {#if i === messages.length - 1}{@render following()}{/if}
          </div>
        {/if}
      {/each}
      {#if atEnd && !endsInReply}{@render following()}{/if}
    </div>
  </div>
</div>

<Composer onneedmodel={() => (pickerOpen = true)}>
  {#snippet above()}
    {#if messages.length && (thread.fromEnd > NEAR_END || !atEnd)}
      {@const writing = answeringHere()}
      <button
        class="jumpdown"
        class:writing
        title={writing ? 'Follow the reply as it’s written' : 'Go to the end'}
        onclick={toEnd}><Icon name="up" size="sm" /></button
      >
    {/if}
  {/snippet}
</Composer>

<ForkDialog bind:this={forkDialog} />

{#if enlarged}
  <Lightbox images={enlarged.images} bind:index={enlarged.index} onclose={() => (enlarged = null)} />
{/if}

<style>
  .thread-box {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
  }
  .stage {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* nothing in a message may be wider than the column: the conversation never scrolls
       sideways, code blocks and tables scroll inside themselves */
    overflow-x: hidden;
    /* on a phone, scrolling past the end doesn't move the page behind */
    overscroll-behavior: contain;
    /* the thread moves only as the reader or follow-end.svelte.ts moves it, which follows the
       end and keeps what the reader reads in place as messages are drawn above it: the
       browser's scroll anchoring would move it too */
    overflow-anchor: none;
    position: relative;
  }

  /* the empty chat: the model and prompt pickers in the middle */
  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    container-type: inline-size;
    padding: 0 20px 90px;
  }
  :global(.app[data-chat='on']) .empty {
    display: none;
  }
  .pickers {
    --pickers-width: min(660px, 100cqw);
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    gap: 16px;
    width: var(--pickers-width);
  }
  /* this view's model picker and PromptPicker.svelte's, with the menus under them
     (ModelMenu.svelte's and PromptPicker.svelte's) */
  .pickers :global(.picker__btn) {
    width: 100%;
  }
  .pickers :global(.picker__btn span) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pickers :global(.menu) {
    left: 0;
    transform: none;
    max-width: var(--pickers-width);
  }
  .pickers :global(.prompt-picker .menu) {
    width: 380px;
    left: auto;
    right: 0;
  }
  .pickers :global(.menu.open) {
    animation: none;
  }
  @container (max-width: 440px) {
    .pickers {
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }
  }

  .thread,
  .reply {
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .thread {
    max-width: 820px;
    min-width: 0;
    margin: 0 auto;
    padding: 18px 28px 40px;
  }
  :global(.app:not([data-chat='on'])) .thread {
    display: none;
  }
  /* a reply, in the room it keeps under its question, and what follows the newest */
  .reply {
    min-width: 0;
  }
  /* the button back to the end, above the message box (Composer.svelte's .composer-wrap) */
  .jumpdown {
    position: absolute;
    left: 50%;
    bottom: calc(100% + 12px);
    transform: translateX(-50%);
    z-index: 5;
    width: 34px;
    height: 34px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--ink-muted);
    box-shadow: var(--sh-bar);
    cursor: pointer;
  }
  .jumpdown:hover {
    color: var(--ink);
  }
  /* Icon.svelte's arrow, turned to point down */
  .jumpdown :global(svg) {
    transform: rotate(180deg);
  }
  /* a reply still being written below: a dot that breathes on the button */
  .jumpdown.writing::after {
    content: '';
    position: absolute;
    top: 1px;
    right: 1px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
    animation: writing 1.2s ease-in-out infinite;
  }
  @keyframes writing {
    50% {
      opacity: 0.3;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .jumpdown.writing::after {
      animation: none;
    }
  }
  /* a phone's width: the column comes closer to its edges */
  @media (max-width: 700px) {
    .thread {
      padding: 14px 14px 32px;
    }
  }
</style>
