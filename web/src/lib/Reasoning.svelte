<script lang="ts">
  // The model's reasoning, in a block that opens and closes. Whether it is open is the user's
  // choice: a click is kept on the message, and the choice made while the model was thinking
  // becomes the default for the next replies.
  import { saveReasoningOpen, type Msg } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { renderMarkdown } from './markdown'
  import { settings } from './settings.svelte'
  import { nf } from './util'

  let { msg, streaming }: { msg: Msg; streaming: boolean } = $props()

  const open = $derived(msg.thinkOpen ?? (streaming ? settings.thinkOpenLive : false))

  function ontoggle(e: Event) {
    const isOpen = (e.currentTarget as HTMLDetailsElement).open
    if (isOpen === open) return // the page's own change, not a click
    msg.thinkOpen = isOpen
    if (streaming) settings.thinkOpenLive = isOpen
    else saveReasoningOpen(msg, isOpen)
  }

  // while it grows, the block follows the newest lines if the reader is at its end
  let body: HTMLDivElement | undefined = $state()
  let followEnd = true
  $effect.pre(() => {
    void msg.reasoning
    if (body) followEnd = body.scrollHeight - body.scrollTop - body.clientHeight < 28
  })
  $effect(() => {
    void msg.reasoning
    if (body && followEnd && streaming) body.scrollTop = body.scrollHeight
  })
</script>

<details class="thinking" {open} {ontoggle}>
  <summary>
    <Icon name="bulb" size="sm" />
    <span class="tlabel">{streaming && !msg.content ? 'Thinking' : 'Reasoning'}</span>
    <small class="tcount">{nf(msg.reasoning?.length ?? 0)} characters</small>
    <Icon name="chev" size="sm" />
  </summary>
  <div class="thinking__body" bind:this={body}>{@html renderMarkdown(msg.reasoning ?? '')}</div>
</details>

<style>
  .thinking {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .thinking > summary {
    list-style: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 13px;
    cursor: pointer;
    font-size: 13px;
    font-weight: 500;
    color: var(--ink-muted);
  }
  .thinking > summary::-webkit-details-marker {
    display: none;
  }
  .thinking > summary:hover {
    color: var(--ink);
  }
  /* the chevron points right while the block is closed, and turns down as it opens */
  .thinking > summary > :global(.ic:last-child) {
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .thinking[open] > summary > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .thinking > summary > :global(.ic:last-child) {
      transition: none;
    }
  }
  .tcount {
    margin-left: 6px;
    font-size: 11.5px;
    color: var(--ink-muted);
    opacity: 0.8;
    font-variant-numeric: tabular-nums;
  }
  .thinking__body {
    padding: 0 13px 12px;
    font-size: 13px;
    color: var(--ink-muted);
    line-height: 1.6;
    max-height: 42vh;
    overflow-y: auto;
    overscroll-behavior: contain;
    scrollbar-width: thin;
    overflow-wrap: anywhere;
  }
  /* the HTML markdown.ts writes */
  .thinking__body :global(p) {
    margin: 0 0 8px;
  }
  .thinking__body :global(ul) {
    margin: 0;
    padding-left: 22px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
</style>
