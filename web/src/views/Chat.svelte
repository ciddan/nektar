<script lang="ts">
  // A conversation: the thread of its messages, which follows the reply being written, over the
  // message box. A new chat shows the model and prompt pickers in the thread's place.
  import AssistantMessage from '../lib/AssistantMessage.svelte'
  import { answeringHere, chat, joinTurn, stop } from '../lib/chat.svelte'
  import { clickElsewhere } from '../lib/click-elsewhere'
  import Composer from '../lib/Composer.svelte'
  import { siblingsByParent, store, type Msg } from '../lib/convs.svelte'
  import { modelName } from '../lib/engine.svelte'
  import ForkDialog from '../lib/ForkDialog.svelte'
  import Icon from '../lib/Icon.svelte'
  import Lightbox from '../lib/Lightbox.svelte'
  import PictureNote from '../lib/PictureNote.svelte'
  import ModelMenu from '../lib/ModelMenu.svelte'
  import PromptPicker from '../lib/PromptPicker.svelte'
  import QueuedMessages from '../lib/QueuedMessages.svelte'
  import { loadQueue, queue, shownQueue, watchQueue } from '../lib/queue.svelte'
  import { settings } from '../lib/settings.svelte'
  import SummaryDivider from '../lib/SummaryDivider.svelte'
  import UserMessage from '../lib/UserMessage.svelte'
  import { untrack } from 'svelte'

  let pickerOpen = $state(false)
  let stage: HTMLDivElement | undefined = $state()
  let forkDialog: ForkDialog | undefined = $state()

  const messages = $derived(store.cur?.messages ?? [])
  /** the messages beside each other, as branches, by the message they follow */
  const siblings = $derived(store.cur ? siblingsByParent(store.cur) : new Map<string, Msg[]>())
  const siblingsOf = (m: Msg) => siblings.get(m.parent ?? '') ?? [m]
  /** the question whose text is being edited, in place */
  let editing = $state<string | null>(null)
  /** the pictures shown large: a message's, from the one clicked */
  let enlarged = $state<{ images: string[]; index: number } | null>(null)

  // A conversation opened while the server writes its reply (this page reloaded, or another
  // started it) shows the reply being written, and what is queued after it.
  $effect(() => {
    const conv = store.cur
    untrack(() => {
      void loadQueue(conv?.id).then(() => {
        if (conv) watchQueue()
      })
      if (conv) void joinTurn(conv)
    })
  })

  // A queued edit taken back to change opens its question's box again, with the queued text.
  $effect(() => {
    const id = queue.reopen?.id
    if (id && messages.some((m) => m.id === id)) editing = id
  })

  // The thread follows the reply only while the reader stays at the bottom: scrolling up lets
  // go, coming back to the bottom takes it again.
  let stickToEnd = true
  let lastTop = 0
  let farFromEnd = $state(0)
  function onscroll() {
    if (!stage) return
    const d = stage.scrollHeight - stage.scrollTop - stage.clientHeight
    if (d <= 2) stickToEnd = true
    else if (stage.scrollTop < lastTop - 0.5) stickToEnd = false
    lastTop = stage.scrollTop
    farFromEnd = d
  }
  function toEnd() {
    if (!stage) return
    stage.scrollTop = stage.scrollHeight
    stickToEnd = true
    lastTop = stage.scrollTop
    farFromEnd = 0
  }
  $effect(() => {
    // anything that grows the last message, or what is queued after it
    const m = messages.at(-1)
    void [messages.length, m?.content, m?.reasoning, m?.steps?.length, m?.stats, shownQueue().length]
    if (stickToEnd) requestAnimationFrame(toEnd)
  })
  // a newly opened conversation starts at its end
  $effect(() => {
    void store.cur?.id
    enlarged = null
    editing = null
    stickToEnd = true
    requestAnimationFrame(toEnd)
  })

  /** Escape stops the reply, unless it closes something: a picture shown large, a menu, the
   * title being edited. Each of those marks its Escape as handled. */
  function stopOnEscape(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented) return
    if (answeringHere()) stop()
  }
</script>

<svelte:window onkeydown={stopOnEscape} />

<div class="stage" bind:this={stage} {onscroll}>
  <div class="empty">
    <div class="pickers">
      <div class="picker">
        <button
          class="picker__btn"
          use:clickElsewhere={() => (pickerOpen = false)}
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
  <div class="thread" aria-busy={store.loading}>
    {#if store.loading}<p role="status">Loading conversation…</p>{/if}
    {#each messages as m, i (m.id)}
      {#if m.summary}<SummaryDivider summary={m.summary} />{/if}
      {#if m.event}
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
      {:else}
        <AssistantMessage
          msg={m}
          last={i === messages.length - 1}
          streaming={answeringHere() && chat.replying && i === messages.length - 1}
          siblings={siblingsOf(m)}
          onfork={() => forkDialog?.open(m)}
        />
      {/if}
    {/each}
    <QueuedMessages />
    {#if answeringHere() && !chat.replying}
      <p class="status-line" role="status">
        <span class="dots"><i></i><i></i><i></i></span>Summarizing the earlier messages
      </p>
    {:else if chat.compactFailed?.conv === store.cur?.id}
      <p class="notice" role="alert">Couldn't summarize the earlier messages: {chat.compactFailed?.message}</p>
    {/if}
  </div>
</div>

<Composer onsend={() => (stickToEnd = true)} onneedmodel={() => (pickerOpen = true)}>
  {#snippet above()}
    {#if messages.length && farFromEnd > 160}
      <button class="jumpdown" title="Go to the end" onclick={toEnd}><Icon name="up" size="sm" /></button>
    {/if}
  {/snippet}
</Composer>

<ForkDialog bind:this={forkDialog} />

{#if enlarged}
  <Lightbox images={enlarged.images} bind:index={enlarged.index} onclose={() => (enlarged = null)} />
{/if}

<style>
  .stage {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* nothing in a message may be wider than the column: the conversation never scrolls
       sideways, code blocks and tables scroll inside themselves */
    overflow-x: hidden;
    /* on a phone, scrolling past the end doesn't move the page behind */
    overscroll-behavior: contain;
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

  .thread {
    max-width: 820px;
    min-width: 0;
    margin: 0 auto;
    padding: 18px 28px 40px;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  :global(.app:not([data-chat='on'])) .thread {
    display: none;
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
  /* a phone's width: the column comes closer to its edges */
  @media (max-width: 700px) {
    .thread {
      padding: 14px 14px 32px;
    }
  }
</style>
