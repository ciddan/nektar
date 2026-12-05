<script lang="ts">
  import AssistantMessage from '../lib/AssistantMessage.svelte'
  import { chat, stop, submit } from '../lib/chat.svelte'
  import { store } from '../lib/convs.svelte'
  import { engine } from '../lib/engine.svelte'
  import Icon from '../lib/Icon.svelte'
  import ModelMenu from '../lib/ModelMenu.svelte'
  import { settings } from '../lib/settings.svelte'
  import { pretty } from '../lib/util'

  let text = $state('')
  let pickerOpen = $state(false)
  let plusOpen = $state(false)
  let hint = $state('')
  let input: HTMLTextAreaElement | undefined = $state()
  let stage: HTMLDivElement | undefined = $state()

  const messages = $derived(store.cur?.messages ?? [])
  const canSend = $derived(!chat.busy && text.trim().length > 0)

  function say(message: string) {
    hint = message
    setTimeout(() => {
      if (hint === message) hint = ''
    }, 3000)
  }

  async function send() {
    if (chat.busy) return stop()
    const v = text.trim()
    if (!v) return
    if (!engine.online) return say('flm serve is not answering: see Settings.')
    if (!settings.model) {
      pickerOpen = true
      return say('Choose a model first.')
    }
    text = ''
    stickToEnd = true
    await submit(v)
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      send()
    }
  }

  // the box grows with its text, up to 200 px
  $effect(() => {
    void text
    if (!input) return
    input.style.height = 'auto'
    input.style.height = Math.min(input.scrollHeight, 200) + 'px'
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
    // anything that grows the last message
    const m = messages.at(-1)
    void [messages.length, m?.content, m?.reasoning, m?.steps?.length, m?.stats]
    if (stickToEnd) requestAnimationFrame(toEnd)
  })
  // a newly opened conversation starts at its end
  $effect(() => {
    void store.cur?.id
    stickToEnd = true
    requestAnimationFrame(toEnd)
  })
</script>

<svelte:window
  onkeydown={(e) => e.key === 'Escape' && stop()}
  onclick={() => {
    pickerOpen = false
    plusOpen = false
  }}
/>

<div class="stage" bind:this={stage} {onscroll}>
  <div class="empty">
    <div class="picker">
      <button
        class="picker__btn"
        onclick={(e) => {
          e.stopPropagation()
          pickerOpen = !pickerOpen
        }}
      >
        <Icon name="chip" /><span>{settings.model ? pretty(settings.model) : 'Choose a model'}</span><Icon
          name="chev"
          size="sm"
        />
      </button>
      <ModelMenu open={pickerOpen} onpick={() => (pickerOpen = false)} />
    </div>
  </div>
  <div class="thread">
    {#each messages as m, i (i)}
      {#if m.role === 'user'}
        <div class="msg-user">
          {#each m.images ?? [] as src, k (k)}<img class="msgimg" {src} alt="Attached" />{/each}
          {m.content}
        </div>
      {:else}
        <AssistantMessage
          msg={m}
          last={i === messages.length - 1}
          streaming={chat.busy && i === messages.length - 1}
        />
      {/if}
    {/each}
  </div>
</div>

<div class="dock">
  <div class="composer-wrap">
    {#if messages.length && farFromEnd > 160}
      <button class="jumpdown" title="Go to the end" onclick={toEnd}><Icon name="up" size="sm" /></button>
    {/if}
    <div class="composer">
      <span class="popwrap">
        <button
          class="btn-icon"
          title="Options"
          onclick={(e) => {
            e.stopPropagation()
            plusOpen = !plusOpen
          }}><Icon name="plus" /></button
        >
        <div class="pop pop--up" class:open={plusOpen}>
          {#if engine.webOk}
            <button onclick={() => (settings.web = !settings.web)}>
              <Icon name="search" size="sm" />Web search<small>{settings.web ? 'On' : 'Off'}</small>
            </button>
          {/if}
          <button onclick={() => (settings.reason = !settings.reason)}>
            <Icon name="bulb" size="sm" />Reasoning<small>{settings.reason ? 'On' : 'Off'}</small>
          </button>
        </div>
      </span>
      <textarea
        rows="1"
        placeholder="Write a message..."
        bind:this={input}
        bind:value={text}
        {onkeydown}
      ></textarea>
      <button
        class="send"
        class:ready={canSend}
        class:stop={chat.busy}
        title={chat.busy ? 'Stop' : 'Send'}
        onclick={send}><Icon name={chat.busy ? 'stop' : 'up'} size="sm" /></button
      >
    </div>
  </div>
  <div class="hint">
    {#if settings.web && engine.webOk}
      <button class="webchip" title="Web search is on: click to turn it off" onclick={() => (settings.web = false)}>
        <Icon name="search" size="xs" />Web search<Icon name="x" size="xs" />
      </button>
      <span class="spacer"></span>
    {/if}
    <span>{hint || (chat.busy ? 'Esc to stop' : 'Enter to send · Shift+Enter for a new line')}</span>
  </div>
</div>
