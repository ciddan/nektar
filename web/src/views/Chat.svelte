<script lang="ts">
  import AssistantMessage from '../lib/AssistantMessage.svelte'
  import AttachChips from '../lib/AttachChips.svelte'
  import BranchSwitch from '../lib/BranchSwitch.svelte'
  import CopyButton from '../lib/CopyButton.svelte'
  import DeleteMessage from '../lib/DeleteMessage.svelte'
  import EditedMark from '../lib/EditedMark.svelte'
  import { saveOriginal } from '../lib/export'
  import ForkDialog from '../lib/ForkDialog.svelte'
  import MessageEditor from '../lib/MessageEditor.svelte'
  import {
    addDocs,
    addFiles,
    addImages,
    DOC_TYPES,
    hasAttachments,
    stillReading,
    take,
  } from '../lib/attachments.svelte'
  import { untrack } from 'svelte'
  import { answeringHere, chat, joinTurn, stop, submit } from '../lib/chat.svelte'
  import { siblingsByParent, store, type Msg, type StoredFile } from '../lib/convs.svelte'
  import { composer, draftKey, openDraft, saveDraftNow } from '../lib/drafts.svelte'
  import { inApp, onDroppedFiles, pastedFiles, pastesFileAddresses } from '../lib/desktop'
  import { engine, modelName, readsImages, refresh } from '../lib/engine.svelte'
  import Icon from '../lib/Icon.svelte'
  import { storedImage } from '../lib/stored-image'
  import { byteSize } from '../lib/util'
  import Lightbox from '../lib/Lightbox.svelte'
  import Markdown from '../lib/Markdown.svelte'
  import Mascot from '../lib/mascot/Mascot.svelte'
  import PictureNote from '../lib/PictureNote.svelte'
  import { jobsIn, type Job } from '../lib/jobs.svelte'
  import { skipLook } from '../lib/turns-api'
  import ModelMenu from '../lib/ModelMenu.svelte'
  import PromptPicker from '../lib/PromptPicker.svelte'
  import SummaryDivider from '../lib/SummaryDivider.svelte'
  import { settings } from '../lib/settings.svelte'
  import { findSkill, usableSkills } from '../lib/skills.svelte'

  /** the open chat's draft: the message being written, and what goes with it */
  const draft = $derived(composer.draft)
  let pickerOpen = $state(false)
  let plusOpen = $state(false)
  /** the skill the user chose for the next message */
  const nextSkill = $derived(findSkill(draft.skill))
  let hint = $state('')
  let input: HTMLTextAreaElement | undefined = $state()
  let stage: HTMLDivElement | undefined = $state()
  let imagePicker: HTMLInputElement | undefined = $state()
  let docPicker: HTMLInputElement | undefined = $state()

  const messages = $derived(store.cur?.messages ?? [])
  /** the messages beside each other, as branches, by the message they follow */
  const siblings = $derived(store.cur ? siblingsByParent(store.cur) : new Map<string, Msg[]>())
  const siblingsOf = (m: Msg) => siblings.get(m.parent ?? '') ?? [m]
  /** the question whose text is being edited, in place */
  let editing = $state<string | null>(null)
  let forkDialog: ForkDialog | undefined = $state()
  const canSend = $derived(!chat.busy && !store.loading && !stillReading() && (draft.text.trim().length > 0 || hasAttachments()))

  const ELSEWHERE = 'Nektar is still answering in another chat.'

  // Pictures made in the background for this chat: those ComfyUI is making, and those done whose
  // look waits for the reply being written.
  const making = $derived(jobsIn(store.cur?.id).filter((j) => !j.landed))
  const ready = $derived(jobsIn(store.cur?.id).filter((j) => j.landed && j.look))
  let now = $state(Date.now())
  $effect(() => {
    if (!making.length) return
    now = Date.now()
    const tick = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(tick)
  })
  const makingFor = $derived.by(() => {
    const started = making.map((j) => j.step.started ?? now)
    return started.length ? Math.max(0, Math.round((now - Math.min(...started)) / 1000)) : 0
  })
  const toStep = (job: Job) =>
    document
      .getElementById(`step-${job.reply}-${job.at}`)
      ?.scrollIntoView({ behavior: 'smooth', block: 'center' })

  // The composer shows the open chat's draft.
  $effect(() => {
    const key = draftKey(store.cur)
    untrack(() => openDraft(key))
  })

  // A conversation opened while the server writes its reply (this page reloaded, or another
  // started it) shows the reply being written.
  $effect(() => {
    const conv = store.cur
    if (conv) untrack(() => void joinTurn(conv))
  })

  function say(message: string) {
    hint = message
    setTimeout(() => {
      if (hint === message) hint = ''
    }, 3000)
  }

  async function send() {
    if (answeringHere()) return stop()
    if (chat.busy) return say(ELSEWHERE)
    if (store.loading) return
    if (!engine.online && !engine.error) {
      const current = store.cur
      await refresh()
      if (chat.busy || store.loading || store.cur !== current) return
    }
    let v = draft.text.trim()
    if (!v && !hasAttachments()) return
    if (stillReading()) return say('Still reading the attachments.')
    if (!engine.online) return say('flm serve is not answering: see Settings.')
    if (!settings.model) {
      pickerOpen = true
      return say('Choose a model first.')
    }
    if (draft.images.length && !readsImages())
      return say("This model doesn't read images: remove them or choose another model.")
    const extra = take()
    if (!v && extra.docs)
      v =
        extra.docs.length === 1
          ? 'Read the document and tell me what it is about.'
          : 'Read the documents and tell me what they are about.'
    draft.text = ''
    saveDraftNow()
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

  /** A touchscreen's keyboard has no Shift+Enter: there Enter makes a new line, and the send
   * button sends. */
  const touch = matchMedia('(pointer: coarse)').matches

  const keysHint = touch ? '' : 'Enter to send · Shift+Enter for a new line'

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey && !touch) {
      e.preventDefault()
      send()
    }
  }

  // the box grows with its text, up to 200 px
  $effect(() => {
    void draft.text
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
    editing = null
    stickToEnd = true
    requestAnimationFrame(toEnd)
  })

  /** the pictures shown large: a message's, from the one clicked */
  let enlarged = $state<{ images: string[]; index: number } | null>(null)

  /** Escape stops the reply, unless it closes something: the pictures shown large, a menu, the
   * title being edited */
  function stopOnEscape(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented || enlarged) return
    if (answeringHere()) stop()
  }
</script>

<svelte:window
  onkeydown={stopOnEscape}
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
    {#each messages as m, i (m.id)}
      {#if m.summary}<SummaryDivider summary={m.summary} />{/if}
      {#if m.event}
        <PictureNote
          note={m}
          asked={messages.find((n) => n.id === m.about)}
          onenlarge={(images, index) => (enlarged = { images, index })}
        />
      {:else if m.role === 'user'}
        <div class="turn-user">
        <div class="msg-user" class:msg-user--editing={editing === m.id}>
          {#if m.docs?.length || m.files?.length}
            <div class="msgdocs">
              {#each m.docs ?? [] as d, k (k)}
                {@const pages = d.pages ? ` · ${d.pages} ${d.pages === 1 ? 'page' : 'pages'}` : ''}
                {@const original = m.files?.find((f) => f.name === d.name)}
                {#if original}
                  {@render savable(original, pages)}
                {:else}
                  <span class="msgdoc" title={d.name}><Icon name="file" size="xs" />{d.name}{pages}</span>
                {/if}
              {/each}
              <!-- the pictures' originals, which have no chip of their own -->
              {#each m.files?.filter((f) => !m.docs?.some((d) => d.name === f.name)) ?? [] as f (f.hash)}
                {@render savable(f, '')}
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
          {#if editing === m.id}
            <MessageEditor msg={m} onclose={() => (editing = null)} />
          {:else if m.content}
            <!-- as Markdown, like a reply, but without citations or the HTML page preview,
                 which AssistantMessage adds; editing and Copy keep the raw text -->
            <div class="msg-user__text"><Markdown text={m.content} /></div>
          {/if}
        </div>
        {#if editing !== m.id}
          <div class="msg-user__actions">
            <EditedMark when={m.edited} />
            <BranchSwitch msg={m} siblings={siblingsOf(m)} />
            <span class="on-hover">
              <CopyButton text={m.content} title="Copy message" />
              <button
                class="btn-icon"
                title={answeringHere() ? 'Nektar is answering in this chat' : 'Edit the message'}
                disabled={answeringHere()}
                onclick={() => (editing = m.id)}><Icon name="edit" size="sm" /></button
              >
              <button
                class="btn-icon"
                title={answeringHere() ? 'Nektar is answering in this chat' : 'Fork the conversation'}
                disabled={answeringHere()}
                onclick={() => forkDialog?.open(m)}><Icon name="fork" size="sm" /></button
              >
              <DeleteMessage msg={m} />
            </span>
          </div>
        {/if}
        </div>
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
    {#if answeringHere() && !chat.replying}
      <p class="status-line" role="status">
        <span class="dots"><i></i><i></i><i></i></span>Summarizing the earlier messages
      </p>
    {:else if chat.compactFailed?.conv === store.cur?.id}
      <p class="notice" role="alert">Couldn't summarize the earlier messages: {chat.compactFailed?.message}</p>
    {/if}
  </div>
</div>

<div class="dock">
  <AttachChips />
  {#if making.length || ready.length}
    <div class="jobs" role="status">
      {#if making.length}
        <button class="jobline" title="Go to it" onclick={() => toStep(making[0]!)}>
          <span class="jobdot"></span>
          {making.length === 1 ? '1 picture' : `${making.length} pictures`} in the making · {makingFor} s
        </button>
      {/if}
      {#each ready as job (job.job)}
        <span class="jobline jobline--ready">
          <Icon name="check" size="xs" />Picture ready · Nektar looks at it after this reply
        </span>
        <button class="sbtn" onclick={() => void skipLook(job.job).catch(() => {})}>Skip the look</button>
      {/each}
    </div>
  {/if}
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
          {#if usableSkills().length}
            <div class="pop__label">Skill for this message</div>
            <div class="pop__skills">
              {#each usableSkills() as skill (skill.id)}
                <button
                  aria-pressed={draft.skill === skill.id}
                  title={skill.description}
                  onclick={() => {
                    draft.skill = draft.skill === skill.id ? null : skill.id
                    input?.focus()
                  }}
                >
                  <Icon name="spark2" size="sm" /><span class="pop__name">{skill.name}</span>
                  {#if draft.skill === skill.id}<Icon name="check" size="sm" />{/if}
                </button>
              {/each}
            </div>
          {/if}
        </div>
      </span>
      <textarea
        rows="1"
        placeholder="Write a message..."
        bind:this={input}
        bind:value={composer.draft.text}
        {onkeydown}
        {onpaste}
      ></textarea>
      <button
        class="send"
        class:ready={canSend}
        class:stop={answeringHere()}
        title={answeringHere() ? 'Stop' : 'Send'}
        onclick={send}><Icon name={answeringHere() ? 'stop' : 'up'} size="sm" /></button
      >
    </div>
  </div>
  <div class="hint">
    {#if nextSkill}
      <button
        class="webchip"
        title="The reply follows this skill: click to let the model choose"
        onclick={() => (draft.skill = null)}
      >
        <Icon name="spark2" size="xs" />{nextSkill.name}<Icon name="x" size="xs" />
      </button>
      {#if !(settings.web && engine.webOk)}<span class="spacer"></span>{/if}
    {/if}
    {#if settings.web && engine.webOk}
      <button class="webchip" title="Web search is on: click to turn it off" onclick={() => (settings.web = false)}>
        <Icon name="search" size="xs" />Web search<Icon name="x" size="xs" />
      </button>
      <span class="spacer"></span>
    {/if}
    <span
      >{hint ||
        (answeringHere() ? (touch ? '' : 'Esc to stop') : chat.busy ? ELSEWHERE : keysHint)}</span
    >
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

<ForkDialog bind:this={forkDialog} />

<!-- an original kept of what was attached: a click saves it as it was -->
{#snippet savable(file: StoredFile, detail: string)}
  <button
    class="msgdoc msgdoc--save"
    title="Save {file.name} as it was attached ({byteSize(file.size)})"
    onclick={() => saveOriginal(file)}><Icon name="download" size="xs" />{file.name}{detail}</button
  >
{/snippet}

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
  .turn-user {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
  }
  .msg-user__actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .msg-user__actions :global(.btn-icon) {
    width: 32px;
    height: 32px;
  }
  .msg-user__actions .on-hover {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }
  /* with a pointer, a question's actions show when it is hovered or focused; on a touchscreen,
     always */
  @media (hover: hover) {
    .turn-user:not(:hover, :focus-within) .on-hover {
      opacity: 0;
    }
  }
  .msg-user {
    align-self: flex-end;
    max-width: 85%;
    padding: 11px 16px;
    border-radius: 18px 18px 6px 18px;
    background: var(--surface-2);
    border: 1px solid var(--line-soft);
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  /* A question's Markdown: closer and plainer than a reply's, so a short question looks like
     plain text. Inline code takes the page's surface, as the bubble already has --surface-2. */
  .msg-user__text {
    min-width: 0;
  }
  .msg-user__text :global(.md) {
    gap: 8px;
    line-height: inherit;
  }
  .msg-user__text :global(code.inl) {
    background: var(--surface);
  }
  .msg-user--editing {
    width: 85%;
  }
  /* On a phone, a question takes the thread's whole width, as a reply does, so its code and
     tables have room; its background and border tell it from a reply. */
  @media (max-width: 700px) {
    .msg-user {
      width: 100%;
      max-width: 100%;
    }
  }
  .msgimg {
    display: block;
    padding: 0;
    margin-bottom: 8px;
    border: 0;
    background: none;
    cursor: zoom-in;
  }
  .msgimg img {
    display: block;
    max-width: 240px;
    max-height: 200px;
    border-radius: 10px;
    border: 1px solid var(--line);
  }
  .msgimg:hover img,
  .msgimg:focus-visible img {
    border-color: var(--accent);
  }
  .msgdocs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 8px;
    white-space: normal;
  }
  .msgdoc--save {
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
  }
  .msgdoc--save:hover,
  .msgdoc--save:focus-visible {
    border-color: var(--accent);
    color: var(--ink);
  }
  .msgdoc {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 4px 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 12.5px;
    color: var(--ink-soft);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* the message box */
  .dock {
    z-index: 1;
    flex: none;
    padding: 0 24px 18px;
    position: relative;
  }
  /* the pictures being made in the background, above the composer */
  .jobs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    max-width: 930px;
    margin: 0 auto 8px;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  .jobline {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 4px 11px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--surface);
    color: inherit;
    font: inherit;
    font-variant-numeric: tabular-nums;
  }
  button.jobline {
    cursor: pointer;
  }
  button.jobline:hover {
    color: var(--ink);
  }
  .jobdot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    animation: making 1.2s ease-in-out infinite;
  }
  @keyframes making {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .jobdot {
      animation: none;
    }
  }
  .composer-wrap {
    position: relative;
    max-width: 930px;
    margin: 0 auto;
  }
  .composer {
    position: relative;
    z-index: 4;
    display: flex;
    align-items: flex-end;
    gap: 10px;
    min-height: 58px;
    padding: 10px 10px 10px 14px;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
    box-shadow: var(--sh-bar);
    transition: border-color var(--dur);
  }
  .composer:focus-within {
    border-color: color-mix(in srgb, var(--ink) 28%, var(--line));
  }
  .composer textarea {
    flex: 1;
    border: 0;
    outline: 0;
    resize: none;
    background: transparent;
    color: var(--ink);
    font: 400 16px/1.5 var(--font);
    padding: 6px 4px;
    max-height: 200px;
    min-height: 24px;
    /* a text field's own width, about 20 characters, would push the send button out of a narrow
       box: it takes what is left beside the buttons instead */
    min-width: 0;
  }
  .composer textarea::placeholder {
    color: var(--ink-muted);
  }
  .composer .btn-icon {
    color: var(--ink-soft);
  }
  .pop--up {
    top: auto;
    bottom: calc(100% + 10px);
    left: 0;
    right: auto;
  }
  .send {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border: 0;
    border-radius: 50%;
    background: var(--surface-3);
    color: var(--ink-muted);
    cursor: pointer;
    transition:
      background var(--dur),
      color var(--dur);
  }
  .send.ready,
  .send.stop {
    background: var(--ink);
    color: var(--bg);
  }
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
  /* a phone's width: the column and the message box come closer to its edges */
  @media (max-width: 700px) {
    .thread {
      padding: 14px 14px 32px;
    }
    .dock {
      padding: 0 10px 10px;
    }
    .composer {
      gap: 6px;
      min-height: 52px;
      padding: 7px 7px 7px 8px;
    }
    /* the hummingbird would stand on the reply's last lines: there's no margin beside them */
    .composer-wrap :global(.mascot) {
      display: none;
    }
  }
  .hint {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    max-width: 930px;
    margin: 8px auto 0;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .pop__label {
    padding: 10px 12px 4px;
    border-top: 1px solid var(--line-soft);
    margin-top: 4px;
    font-size: 12px;
    color: var(--ink-muted);
  }
  .pop__skills {
    max-height: 220px;
    overflow-y: auto;
  }
  .pop__skills button[aria-pressed='true'] {
    color: var(--accent-text);
  }
  .pop__name {
    max-width: 240px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .webchip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 8px 0 10px;
    margin: 0;
    border-radius: 999px;
    border: 1px solid transparent;
    background: var(--accent-tint);
    color: var(--accent-text);
    font-size: 12px;
    font-weight: 700;
    cursor: pointer;
  }
</style>
