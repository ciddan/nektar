<script lang="ts">
  // Forks the open conversation at a message: a new conversation with the shown branch up to it,
  // or from it on. A fork from a message can start with a summary of the messages before it: the
  // one already made, or one the model writes while the dialog waits.
  import { stop, summaryBefore } from './chat.svelte'
  import { forkConversation, store, type Msg } from './convs.svelte'

  let dialog = $state<HTMLDialogElement>()
  let msg = $state<Msg | null>(null)
  let mode = $state<'to' | 'from'>('to')
  let withSummary = $state(false)
  let summarizing = $state(false)
  let error = $state('')

  /** where the message is on the shown branch */
  const at = $derived(msg ? (store.cur?.messages.indexOf(msg) ?? -1) : -1)

  export function open(m: Msg) {
    msg = m
    mode = 'to'
    // a summary already made costs nothing
    withSummary = !!m.summary
    error = ''
    summarizing = false
    dialog?.showModal()
  }

  function close() {
    if (summarizing) stop()
    dialog?.close()
  }

  async function fork() {
    const conv = store.cur
    const m = msg
    if (!conv || !m || at < 0 || summarizing) return
    let summary: string | undefined
    if (mode === 'from' && withSummary && at > 0) {
      summarizing = true
      error = ''
      try {
        summary = await summaryBefore(conv, m)
      } catch (e) {
        // closed or cancelled meanwhile: nothing to say
        if (summarizing && dialog?.open) error = e instanceof Error ? e.message : String(e)
        summarizing = false
        return
      }
      summarizing = false
      // closed while the summary was written
      if (!dialog?.open || store.cur !== conv) return
    }
    forkConversation(conv, m, mode, summary)
    dialog?.close()
  }
</script>

<dialog
  class="card fork-dialog"
  aria-labelledby="fork-title"
  bind:this={dialog}
  oncancel={(e) => {
    e.preventDefault()
    close()
  }}
>
  <h2 class="h2" id="fork-title">Fork the conversation</h2>
  <p class="sub">A new conversation with part of this one. This one stays as it is.</p>

  <fieldset class="choices" disabled={summarizing} aria-label="What the new conversation keeps">
    <label class="choice">
      <input type="radio" name="fork-mode" value="to" bind:group={mode} />
      <span>Up to here<small>From the first message to this one.</small></span>
    </label>
    <label class="choice">
      <input type="radio" name="fork-mode" value="from" bind:group={mode} />
      <span>From here<small>This message and the ones after it.</small></span>
    </label>
    {#if mode === 'from' && at > 0}
      <label class="choice choice--summary">
        <input type="checkbox" bind:checked={withSummary} />
        <span
          >Start with a summary of the earlier messages<small
            >{msg?.summary
              ? 'The summary already made of them.'
              : 'The model writes it now, before the fork opens.'}</small
          ></span
        >
      </label>
    {/if}
  </fieldset>

  {#if summarizing}
    <p class="status-line" role="status">
      <span class="dots"><i></i><i></i><i></i></span>Summarizing the earlier messages
    </p>
  {/if}
  {#if error}
    <p class="notice" role="alert">Couldn't summarize the earlier messages: {error}</p>
  {/if}

  <div class="row">
    <button class="sbtn" onclick={close}>Cancel</button>
    <button class="sbtn sbtn--primary" disabled={summarizing} onclick={fork}>Fork</button>
  </div>
</dialog>

<style>
  .fork-dialog {
    color: var(--ink);
    width: min(440px, calc(100vw - 32px));
  }
  .fork-dialog::backdrop {
    background: #0008;
  }
  .choices {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin: 16px 0;
    padding: 0;
    border: 0;
  }
  .choice {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    font-size: 14px;
    cursor: pointer;
  }
  .choice input {
    margin-top: 3px;
    accent-color: var(--accent);
  }
  .choice small {
    display: block;
    color: var(--ink-muted);
    font-size: 12px;
  }
  .choice--summary {
    margin-left: 24px;
  }
  .status-line,
  .notice {
    margin: 0 0 14px;
  }
  .row {
    justify-content: flex-end;
  }
</style>
