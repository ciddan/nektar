<script lang="ts">
  // The message box under a conversation: the open chat's draft with what is attached to it, the
  // options beside it, and sending. While Nektar answers, a message is queued instead
  // (queue.svelte.ts), to steer the reply or, with Ctrl+Enter, to be sent after it; and the stop
  // button beside it stops the reply. Files dropped anywhere on
  // the page, or pasted into the box, are attached. Typing `:` and a shortcode, or `/` and a
  // shortcut, opens a picker above the caret (ComposerPickers.svelte).
  import { untrack, type Snippet } from 'svelte'
  import AttachChips from './AttachChips.svelte'
  import {
    addDocs,
    addFiles,
    addImages,
    DOC_TYPES,
    hasAttachments,
    stillReading,
    take,
  } from './attachments.svelte'
  import { stop, submit } from './chat.svelte'
  import { answeringHere, chat } from './turn-state.svelte'
  import ComposerPickers from './ComposerPickers.svelte'
  import { chatLevel, chatRemembers, chatSpeaks, chooseMemories, chooseReasoning, chooseSpeak, store } from './convs.svelte'
  import { inApp, onDroppedFiles, pastedFiles, pastesFileAddresses } from './desktop'
  import { dismissable } from './dismissable'
  import { composer, draftKey, openDraft, saveDraftNow } from './drafts.svelte'
  import { NO_RUNNER, chosen, engine, readsImages, refresh } from './engine.svelte'
  import Icon from './Icon.svelte'
  import Mascot from './mascot/Mascot.svelte'
  import PictureJobs from './PictureJobs.svelte'
  import { chosenChoice, levelChoices, reasoningFrom } from './reasoning'
  import { enqueue } from './queue.svelte'
  import { speechSetUp } from './kokoro-serve.svelte'
  import { codeOn } from './sandbox.svelte'
  import { stopSpeaking, unlock } from './speech-player.svelte'
  import { settings } from './settings.svelte'
  import { findSkill, usableSkills } from './skills.svelte'

  let {
    onneedmodel,
    above,
  }: {
    /** a message was held back for want of a model to send it to */
    onneedmodel: () => void
    /** what floats above the box, as the button back to the thread's end */
    above?: Snippet
  } = $props()

  /** the open chat's draft: the message being written, and what goes with it */
  const draft = $derived(composer.draft)
  /** the skill the user chose for the next message */
  const nextSkill = $derived(findSkill(draft.skill))
  /** what is written can go: sent, or queued while Nektar answers */
  const canSend = $derived(
    !store.loading && !stillReading() && (draft.text.trim().length > 0 || hasAttachments()),
  )
  let plusOpen = $state(false)
  let input: HTMLTextAreaElement | undefined = $state()
  let imagePicker: HTMLInputElement | undefined = $state()
  let docPicker: HTMLInputElement | undefined = $state()
  let pickers: ComposerPickers | undefined = $state()

  // The box shows the open chat's draft.
  $effect(() => {
    const key = draftKey(store.cur)
    untrack(() => openDraft(key))
  })

  // ---- the hint line under the box

  const ELSEWHERE = 'Nektar is answering in another chat: a message waits for it.'
  const CHOOSE_MODEL = 'Choose a model first.'

  /** A touchscreen's keyboard has no Shift+Enter: there Enter makes a new line, and the send
   * button sends. */
  const touch = matchMedia('(pointer: coarse)').matches
  const keysHint = touch ? '' : 'Enter to send · Shift+Enter for a new line'

  const SEND_AFTER = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘+Enter' : 'Ctrl+Enter'
  const STEER_KEYS = `Enter to steer · ${SEND_AFTER} to send after · Esc to stop`

  /** what was last said about the message, for three seconds */
  let said = $state('')
  function say(message: string) {
    said = message
    setTimeout(() => {
      if (said === message) said = ''
    }, 3000)
  }
  const hint = $derived.by(() => {
    if (said) return said
    if (answeringHere()) return touch ? '' : STEER_KEYS
    return chat.busy ? ELSEWHERE : keysHint
  })

  // ---- sending

  /** The send button, and Enter: sends the message, or queues it while Nektar answers. */
  function press() {
    void send(false)
  }

  /** Why the message can't go now, as the hint line says it; null when it can. */
  function whyNot(): string | null {
    if (stillReading()) return 'Still reading the attachments.'
    if (!engine.online) return NO_RUNNER + ': see Settings.'
    if (!settings.model) return CHOOSE_MODEL
    if (draft.images.length && !readsImages())
      return "This model doesn't read images: remove them or choose another model."
    return null
  }

  /** `wait`: a message queued now waits for the reply being written to end, and doesn't steer it. */
  async function send(wait: boolean) {
    if (store.loading) return
    if (chat.busy) return queue(wait)
    // a server that didn't answer a moment ago may answer now
    if (!engine.online && !engine.error) {
      const current = store.cur
      await refresh()
      if (chat.busy || store.loading || store.cur !== current) return
    }
    let text = draft.text.trim()
    if (!text && !hasAttachments()) return
    const why = whyNot()
    if (why) {
      if (why === CHOOSE_MODEL) onneedmodel()
      return say(why)
    }
    const extra = take()
    // documents sent with nothing said about them
    if (!text && extra.docs)
      text =
        extra.docs.length === 1
          ? 'Read the document and tell me what it is about.'
          : 'Read the documents and tell me what they are about.'
    draft.text = ''
    saveDraftNow()
    await submit(text, extra)
  }

  /** Queues what is written: to steer the reply being written here, or, with `wait` or when it
   * can't, to be sent when Nektar is done with what comes before it. */
  async function queue(wait: boolean) {
    let text = draft.text.trim()
    if (!text && !hasAttachments()) return
    const why = whyNot()
    if (why) {
      if (why === CHOOSE_MODEL) onneedmodel()
      return say(why)
    }
    const skill = draft.skill
    const extra = take()
    if (!text && extra.docs)
      text =
        extra.docs.length === 1
          ? 'Read the document and tell me what it is about.'
          : 'Read the documents and tell me what they are about.'
    draft.text = ''
    draft.skill = null
    saveDraftNow()
    const failed = await enqueue(text, extra, skill, { wait })
    if (failed) {
      say(failed)
      // what was written comes back, unless something new was
      if (!draft.text.trim()) draft.text = text
    }
  }

  function onkeydown(e: KeyboardEvent) {
    // an open picker's keys: Up, Down, Enter, Tab and Escape
    if (pickers?.keydown(e)) return
    if (e.key === 'Enter' && !e.shiftKey && !touch) {
      e.preventDefault()
      void send(e.ctrlKey || e.metaKey)
    }
  }

  // the box grows with its text, up to 200 px
  $effect(() => {
    void draft.text
    if (!input) return
    input.style.height = 'auto'
    input.style.height = Math.min(input.scrollHeight, 200) + 'px'
  })

  // ---- the + menu's choices, and the shortcuts that choose them

  function toggleWeb() {
    settings.web = !settings.web
  }

  /** Has this chat's replies read aloud as they're written, or not. The click lets the page play
   * audio later, when a reply comes. */
  function toggleSpeak() {
    const on = !chatSpeaks()
    if (on) unlock()
    else stopSpeaking()
    chooseSpeak(on)
  }

  /** The skill for the next message, or none when it was the one chosen. */
  function toggleSkill(id: string) {
    draft.skill = draft.skill === id ? null : id
    input?.focus()
  }

  /** A skill or + menu item chosen by its shortcut (shortcuts.svelte.ts), as the menu does. */
  function choose(target: string) {
    if (target === 'menu:web') toggleWeb()
    else if (target === 'menu:image') imagePicker?.click()
    else if (target === 'menu:document') docPicker?.click()
    else toggleSkill(target)
  }

  const isChosen = (target: string) =>
    target === 'menu:web' ? settings.web : draft.skill === target

  // ---- attaching

  /** a file picker's choice, handed on, the picker emptied so the same file can be chosen again */
  function picked(e: Event, add: (files: File[], say: (m: string) => void) => unknown) {
    const picker = e.currentTarget as HTMLInputElement
    const files = [...(picker.files ?? [])]
    picker.value = ''
    add(files, say)
  }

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
</script>

<svelte:window {ondragover} {ondrop} />

<div class="dock">
  <AttachChips />
  <PictureJobs />
  <div class="composer-wrap">
    {#if settings.mascot}<Mascot />{/if}
    {@render above?.()}
    <div class="composer">
      <span class="popwrap" use:dismissable={{ open: plusOpen, close: () => (plusOpen = false) }}>
        <button class="btn-icon" title="Options" onclick={() => (plusOpen = !plusOpen)}
          ><Icon name="plus" /></button
        >
        <!-- a choice closes the menu; the reasoning dropdown keeps it open until a level is picked -->
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div
          class="pop pop--up"
          class:open={plusOpen}
          onclick={(e) => {
            if (e.target instanceof Element && e.target.closest('button')) plusOpen = false
          }}
        >
          {#if readsImages()}
            <button onclick={() => imagePicker?.click()}>
              <Icon name="image" size="sm" />Attach an image
            </button>
          {/if}
          <button onclick={() => docPicker?.click()}>
            <Icon name="file" size="sm" />Attach a document
          </button>
          {#if engine.webOk}
            <button onclick={toggleWeb}>
              <Icon name="search" size="sm" />Web search<small>{settings.web ? 'On' : 'Off'}</small>
            </button>
          {/if}
          {#if speechSetUp()}
            <button onclick={toggleSpeak}>
              <Icon name="speaker" size="sm" />Read replies aloud<small>{chatSpeaks() ? 'On' : 'Off'}</small>
            </button>
          {/if}
          {#if settings.memories}
            <button onclick={() => chooseMemories(!chatRemembers())}>
              <Icon name="mem" size="sm" />Memories<small>{chatRemembers() ? 'On' : 'Off'}</small>
            </button>
          {/if}
          {#if chosen()?.reasoning?.kind === 'always'}
            <div class="pop__row"><Icon name="bulb" size="sm" />Reasoning<small>Always on</small></div>
          {:else if levelChoices(chosen()?.reasoning).length}
            <!-- a dropdown, not a row of buttons: the levels side by side are wider than a phone -->
            <label class="pop__row">
              <Icon name="bulb" size="sm" />Reasoning
              <select
                aria-label="Reasoning"
                value={chosenChoice(chatLevel(), chosen()?.reasoning)}
                onchange={(e) => {
                  const level = reasoningFrom(e.currentTarget.value)
                  if (level) chooseReasoning(level)
                  plusOpen = false
                }}
              >
                {#each levelChoices(chosen()?.reasoning) as choice (choice.level)}
                  <option value={choice.level}>{choice.label}</option>
                {/each}
              </select>
            </label>
          {/if}
          {#if usableSkills().length}
            <div class="pop__label">Skill for this message</div>
            <div class="pop__skills">
              {#each usableSkills() as skill (skill.id)}
                <button
                  aria-pressed={draft.skill === skill.id}
                  title={skill.description}
                  onclick={() => toggleSkill(skill.id)}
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
      <ComposerPickers bind:this={pickers} box={input} text={draft.text} chosen={isChosen} onchoose={choose} />
      {#if answeringHere()}
        <button class="send stop" title="Stop" onclick={stop}><Icon name="stop" size="sm" /></button>
      {/if}
      {#if !answeringHere() || canSend}
        <button
          class="send"
          class:ready={canSend}
          title={chat.busy ? 'Queue the message' : 'Send'}
          onclick={press}><Icon name="up" size="sm" /></button
        >
      {/if}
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
    <span>{hint}</span>
  </div>
</div>

<input type="file" accept="image/*" multiple hidden bind:this={imagePicker} onchange={(e) => picked(e, addImages)} />
<!-- with Running code on, any file: one the page can't read is attached for code -->
<input
  type="file"
  accept={codeOn() ? undefined : DOC_TYPES}
  multiple
  hidden
  bind:this={docPicker}
  onchange={(e) => picked(e, addDocs)}
/>

<style>
  .dock {
    z-index: 1;
    flex: none;
    padding: 0 24px 18px;
    position: relative;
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
  /* a phone's width: the message box comes closer to its edges */
  @media (max-width: 700px) {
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
  .pop__label :global(svg) {
    vertical-align: -2px;
    margin-right: 6px;
  }
  .pop__row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 5px 6px 5px 12px;
    font-size: 14px;
    color: var(--ink-soft);
  }
  .pop__row small {
    padding-right: 6px;
  }
  .pop__row select {
    margin-left: auto;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface-2);
    color: var(--ink);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .pop__row select:focus {
    outline: 0;
    border-color: var(--accent);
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
