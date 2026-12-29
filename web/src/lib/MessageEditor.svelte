<script lang="ts">
  // A message's text, edited in place. A question can be saved, or sent again as a new branch
  // beside it, queued while Nektar answers; a reply can only be saved. Ctrl+Enter is the first
  // button, Escape cancels.
  import { sendEdited } from './chat.svelte'
  import { answeringHere, chat } from './turn-state.svelte'
  import { sentFrom } from './context.svelte'
  import { editMessage, store } from './convs.svelte'
  import type { Msg } from './conv-types'
  import { NO_RUNNER, engine, readsImages } from './engine.svelte'
  import { enqueueEdit, queue } from './queue.svelte'
  import { settings } from './settings.svelte'

  let { msg, onclose }: { msg: Msg; onclose: () => void } = $props()

  /** the text it had in the queue, when it is edited again from there, and why it went back */
  // svelte-ignore state_referenced_locally
  const reopened = queue.reopen?.id === msg.id ? queue.reopen : null
  if (reopened) queue.reopen = null
  // the box starts with the message's text, and is the user's from then on
  // svelte-ignore state_referenced_locally
  let text = $state(reopened?.text ?? msg.content)
  let error = $state(reopened?.error ?? '')
  let box: HTMLTextAreaElement | undefined = $state()

  const question = $derived(msg.role === 'user')
  const changed = $derived(text.trim() !== msg.content.trim())
  const empty = $derived(!text.trim() && !msg.images?.length && !msg.docs?.length)

  /** A later summary stands in for this message: the model is no longer sent it. */
  const covered = $derived.by(() => {
    const messages = store.cur?.messages ?? []
    return sentFrom(messages) > messages.indexOf(msg)
  })

  /** Why the question can't be sent again now, if it can't. */
  const cannotSend = $derived(
    !settings.model
      ? 'Choose a model first.'
      : msg.images?.length && !readsImages()
        ? "This model doesn't read images."
        : !engine.online
          ? NO_RUNNER + ': see Settings.'
          : '',
  )
  /** while Nektar answers, the new version waits in the queue */
  const queues = $derived(chat.busy)
  /** while a reply is written here, the conversation can't be changed under it */
  const cannotSave = $derived(answeringHere() ? 'Nektar is answering in this chat.' : '')

  function save() {
    const conv = store.cur
    if (empty || cannotSave) return
    if (conv && changed) editMessage(conv, msg, text.trim())
    onclose()
  }

  function send() {
    if (empty || cannotSend) return
    const edited = text.trim()
    onclose()
    if (queues) void enqueueEdit(msg, edited)
    else void sendEdited(msg, edited)
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      // Escape closes the box here, and doesn't stop a reply
      event.preventDefault()
      onclose()
    } else if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault()
      if (question) send()
      else save()
    }
  }

  // the box grows with its text, up to most of the window
  $effect(() => {
    void text
    if (!box) return
    box.style.height = 'auto'
    box.style.height = Math.min(box.scrollHeight + 2, window.innerHeight * 0.6) + 'px'
  })

  function focusAtEnd(element: HTMLTextAreaElement) {
    element.focus()
    element.setSelectionRange(element.value.length, element.value.length)
  }
</script>

<div class="editor" class:editor--reply={!question}>
  <textarea
    bind:this={box}
    bind:value={text}
    use:focusAtEnd
    {onkeydown}
    aria-label={question ? 'Edit the message' : 'Edit the reply'}
  ></textarea>
  {#if covered}
    <p class="editor__note">
      A later summary stands in for this message: the model is sent the summary, not this text.
    </p>
  {/if}
  {#if error}
    <p class="editor__note" role="alert">{error}</p>
  {/if}
  {#if question && cannotSend}
    <p class="editor__note" role="status">{cannotSend}</p>
  {:else if question && queues}
    <p class="editor__note" role="status">
      Nektar is answering: the new version waits in the queue, and is sent after.
    </p>
  {/if}
  <div class="editor__buttons">
    {#if question}
      <button
        class="sbtn sbtn--primary"
        title={queues
          ? 'Queue it as a new version, beside this one: Ctrl+Enter'
          : 'Send it as a new version, beside this one: Ctrl+Enter'}
        disabled={empty || !!cannotSend}
        onclick={send}>{queues ? 'Save and queue' : 'Save and send'}</button
      >
      <button
        class="sbtn"
        title={cannotSave || 'Change the text, without a new reply'}
        disabled={empty || !!cannotSave}
        onclick={save}>Save</button
      >
    {:else}
      <button class="sbtn sbtn--primary" title="Ctrl+Enter" disabled={empty} onclick={save}>Save</button>
    {/if}
    <button class="sbtn" title="Escape" onclick={onclose}>Cancel</button>
  </div>
</div>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
  }
  textarea {
    width: 100%;
    min-height: 64px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
    color: var(--ink);
    /* 16 px, so a phone doesn't zoom in on it */
    font: 400 16px/1.5 var(--font);
    resize: vertical;
    outline: 0;
  }
  textarea:focus {
    border-color: color-mix(in srgb, var(--ink) 28%, var(--line));
  }
  .editor--reply textarea {
    min-height: 120px;
  }
  .editor__note {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  .editor__buttons {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
  .editor--reply .editor__buttons {
    justify-content: flex-start;
  }
  .editor__buttons .sbtn {
    height: 32px;
    padding: 0 12px;
    font-size: 13px;
  }
</style>
