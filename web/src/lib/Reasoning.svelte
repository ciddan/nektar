<script lang="ts">
  // The model's reasoning, in a block that opens and closes. Whether it is open is the user's
  // choice: a click is kept on the message, and the choice made while the model was thinking
  // becomes the default for the next replies.
  import { saveReasoningOpen, type Msg } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { mdBlock } from './markdown'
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
  <div class="thinking__body" bind:this={body}>{@html mdBlock(msg.reasoning ?? '')}</div>
</details>
