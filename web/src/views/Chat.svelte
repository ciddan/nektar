<script lang="ts">
  import AssistantMessage from '../lib/AssistantMessage.svelte'
  import AttachChips from '../lib/AttachChips.svelte'
  import {
    addDocs,
    addFiles,
    addImages,
    attachments,
    DOC_TYPES,
    hasAttachments,
    stillReading,
    take,
  } from '../lib/attachments.svelte'
  import { chat, stop, submit } from '../lib/chat.svelte'
  import { store } from '../lib/convs.svelte'
  import { inApp, onDroppedFiles, pastedFiles, pastesFileAddresses } from '../lib/desktop'
  import { engine, modelName, readsImages, refresh } from '../lib/engine.svelte'
  import Icon from '../lib/Icon.svelte'
  import { storedImage } from '../lib/stored-image'
  import Lightbox from '../lib/Lightbox.svelte'
  import Mascot from '../lib/mascot/Mascot.svelte'
  import ModelMenu from '../lib/ModelMenu.svelte'
  import PromptPicker from '../lib/PromptPicker.svelte'
  import { settings } from '../lib/settings.svelte'

  let text = $state('')
  let pickerOpen = $state(false)
  let plusOpen = $state(false)
  let hint = $state('')
  let input: HTMLTextAreaElement | undefined = $state()
  let stage: HTMLDivElement | undefined = $state()
  let imagePicker: HTMLInputElement | undefined = $state()
  let docPicker: HTMLInputElement | undefined = $state()

  const messages = $derived(store.cur?.messages ?? [])
  const canSend = $derived(!chat.busy && !store.loading && !stillReading() && (text.trim().length > 0 || hasAttachments()))

  function say(message: string) {
    hint = message
    setTimeout(() => {
      if (hint === message) hint = ''
    }, 3000)
  }

  async function send() {
    if (chat.busy) return stop()
    if (store.loading) return
    if (!engine.online && !engine.error) {
      const current = store.cur
      await refresh()
      if (chat.busy || store.loading || store.cur !== current) return
    }
    let v = text.trim()
    if (!v && !hasAttachments()) return
    if (stillReading()) return say('Still reading the attachments.')
    if (!engine.online) return say('flm serve is not answering: see Settings.')
    if (!settings.model) {
      pickerOpen = true
      return say('Choose a model first.')
    }
    if (attachments.images.length && !readsImages())
      return say("This model doesn't read images: remove them or choose another model.")
    const extra = take()
    if (!v && extra.docs)
      v =
        extra.docs.length === 1
          ? 'Read the document and tell me what it is about.'
          : 'Read the documents and tell me what they are about.'
    text = ''
    stickToEnd = true
    await submit(v, extra)
  }

  /** a file picker's choice, handed on, the picker emptied so the same file can be chosen again */
  function picked(e: Event, add: (files: File[], say: (m: string) => void) => unknown) {
    const picker = e.currentTarget as HTMLInputElement
    const files = [...(picker.files ?? [])]
    picker.value = ''
    add(files, say)
  }

  // files dropped anywhere on the page, or pasted into the message box
  const carriesFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files')
  function ondragover(e: DragEvent) {
    if (carriesFiles(e)) e.preventDefault()
  }
  function ondrop(e: DragEvent) {
    const files = [...(e.dataTransfer?.files ?? [])]
    if (!files.length) return
    e.preventDefault()
    addFiles(files, say)
  }
  function onpaste(e: ClipboardEvent) {
    const data = e.clipboardData
    if (!data) return
    const files = [...data.files]
    if (files.length) {
      e.preventDefault()
      addFiles(files, say)
    } else if (pastesFileAddresses(data)) {
      // in the desktop app, files copied in another app: the app reads them
      e.preventDefault()
      pastedFiles().then(
        (pasted) => addFiles(pasted, say),
        (why) => say(`Couldn't paste the files: ${why}`),
      )
    }
  }
  // in the desktop app, files dropped from another app come from the app
  $effect(() => {
    if (!inApp) return
    return onDroppedFiles(
      (files) => addFiles(files, say),
      (why) => say(`Couldn't read the dropped files: ${why}`),
    )
  })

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
    enlarged = null
    stickToEnd = true
    requestAnimationFrame(toEnd)
  })

  /** the pictures shown large: a message's, from the one clicked */
  let enlarged = $state<{ images: string[]; index: number } | null>(null)
</script>

<svelte:window
  onkeydown={(e) => e.key === 'Escape' && stop()}
  {ondragover}
  {ondrop}
  onclick={() => {
    pickerOpen = false
    plusOpen = false
  }}
/>

<div class="stage" bind:this={stage} {onscroll}>
  <div class="empty">
    <div class="pickers">
      <div class="picker">
        <button
          class="picker__btn"
          onclick={(e) => {
            e.stopPropagation()
            pickerOpen = !pickerOpen
          }}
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
    {#each messages as m, i (i)}
      {#if m.role === 'user'}
        <div class="msg-user">
          {#if m.docs?.length}
            <div class="msgdocs">
              {#each m.docs as d, k (k)}
                <span class="msgdoc" title={d.name}
                  ><Icon name="file" size="xs" />{d.name}{d.pages
                    ? ` · ${d.pages} ${d.pages === 1 ? 'page' : 'pages'}`
                    : ''}</span
                >
              {/each}
            </div>
          {/if}
          {#each m.images ?? [] as hash, k (k)}
            <button
              class="msgimg"
              title="Show the picture larger"
              onclick={() => (enlarged = { images: m.images ?? [], index: k })}
              ><img use:storedImage={hash} alt="Attached" /></button
            >
          {/each}
          {#if m.content}<div class="msg-user__text">{m.content}</div>{/if}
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
  <AttachChips />
  <div class="composer-wrap">
    {#if settings.mascot}<Mascot />{/if}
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
          {#if readsImages()}
            <button onclick={() => imagePicker?.click()}>
              <Icon name="image" size="sm" />Attach an image
            </button>
          {/if}
          <button onclick={() => docPicker?.click()}>
            <Icon name="file" size="sm" />Attach a document<small>PDF, Word, text</small>
          </button>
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
        {onpaste}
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

<input
  type="file"
  accept="image/*"
  multiple
  hidden
  bind:this={imagePicker}
  onchange={(e) => picked(e, addImages)}
/>
<input
  type="file"
  accept={DOC_TYPES}
  multiple
  hidden
  bind:this={docPicker}
  onchange={(e) => picked(e, addDocs)}
/>

{#if enlarged}
  <Lightbox images={enlarged.images} bind:index={enlarged.index} onclose={() => (enlarged = null)} />
{/if}
