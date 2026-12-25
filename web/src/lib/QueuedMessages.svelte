<script lang="ts">
  // The open chat's queued messages on the shown branch, under its last message: each as a faded
  // question, with Send (now, alone), Edit (back into the message box) and Remove. A queued edit
  // says which question it is a new version of, and goes back into that question's box. A queue
  // held after its reply was stopped, or failed, or the server restarted, waits for Resume. While a
  // reply is written, a message says whether it steers that reply or waits for it to end, and can
  // be changed from one to the other.
  import { store } from './convs.svelte'
  import { composer } from './drafts.svelte'
  import Icon from './Icon.svelte'
  import { canSteer, resumeQueue, sendNow, setSteer, shownQueue, steering, unqueue, waitsForReply } from './queue.svelte'
  import { findSkill } from './skills.svelte'
  import type { QueuedMsg } from './turns-api'
  import { storedPreview } from './stored-image'

  const shown = $derived(shownQueue())
  /** the held queues shown, each by the message it follows */
  const held = $derived([...new Set(shown.filter((q) => q.held).map((q) => q.after))])
  /** a message goes back into the box only when the box is empty */
  const boxEmpty = $derived(
    !composer.draft.text.trim() && !composer.draft.images.length && !composer.draft.docs.length,
  )

  /** those the reply being written takes up at its next step */
  const steers = $derived(steering())

  /** Where a queued message is, in a few words. */
  function stateOf(q: QueuedMsg): string {
    if (q.ahead) return 'Sending'
    if (q.held) return 'Waiting'
    if (steers.has(q.id)) return 'At the next step'
    return waitsForReply(q) ? 'After this reply' : 'Queued'
  }

  /** The start of the question a queued edit is a new version of, where the chat shows it. */
  function edited(id: string | null | undefined): string | null {
    const m = id ? store.cur?.messages.find((n) => n.id === id) : undefined
    if (!m) return null
    const text = m.content.trim().replace(/\s+/g, ' ')
    return text.length > 48 ? text.slice(0, 46) + '…' : text || 'a question'
  }
</script>

{#if shown.length}
  <section class="queued" aria-label="Queued messages">
    {#each shown as q (q.id)}
      {@const skill = findSkill(q.skill)}
      {@const replaces = edited(q.edits)}
      <div class="queued__turn">
        {#if q.edits}
          <span class="queued__edits">
            <Icon name="edit" size="xs" />{replaces ? `New version of “${replaces}”` : 'New version of a question'}
          </span>
        {/if}
        <div class="queued__msg">
          {#if q.docs?.length || skill}
            <div class="queued__chips">
              {#if skill}<span class="queued__chip"><Icon name="spark2" size="xs" />{skill.name}</span>{/if}
              {#each q.docs ?? [] as d, k (k)}
                <span class="queued__chip" title={d.name}><Icon name="file" size="xs" />{d.name}</span>
              {/each}
            </div>
          {/if}
          {#if q.images?.length}
            <div class="queued__images">
              {#each q.images as hash, k (k)}<img use:storedPreview={hash} alt="Attached" />{/each}
            </div>
          {/if}
          {#if q.content}<p class="queued__text">{q.content}</p>{/if}
        </div>
        <div class="queued__actions">
          <span class="queued__state">{stateOf(q)}</span>
          {#if canSteer(q)}
            <button
              class="btn-icon"
              title={q.steer
                ? 'Send it after this reply instead'
                : 'Let the reply take it up at its next step'}
              onclick={() => setSteer(q, !q.steer)}><Icon name={q.steer ? 'timer' : 'bolt'} size="sm" /></button
            >
          {/if}
          <button class="btn-icon" title="Send it now" disabled={q.ahead} onclick={() => sendNow(q)}
            ><Icon name="up" size="sm" /></button
          >
          {#if replaces}
            <button
              class="btn-icon"
              title="Edit: back into its question's box"
              disabled={q.ahead}
              onclick={() => unqueue(q, true)}><Icon name="edit" size="sm" /></button
            >
          {:else}
            <button
              class="btn-icon"
              title={boxEmpty ? 'Edit: back into the message box' : 'Empty the message box to edit it'}
              disabled={!boxEmpty || q.ahead}
              onclick={() => unqueue(q, true)}><Icon name="edit" size="sm" /></button
            >
          {/if}
          <button class="btn-icon" title="Remove it" disabled={q.ahead} onclick={() => unqueue(q, false)}
            ><Icon name="trash" size="sm" /></button
          >
        </div>
      </div>
    {/each}
    {#each held as after (after)}
      <p class="queued__held" role="status">
        Stopped: the queued messages wait.
        <button class="sbtn" onclick={() => resumeQueue(after, 'resume')}>Resume</button>
        <button class="sbtn" onclick={() => resumeQueue(after, 'clear')}>Clear</button>
      </p>
    {/each}
  </section>
{/if}

<style>
  .queued {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .queued__turn {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
  }
  .queued__msg {
    max-width: 85%;
    padding: 9px 14px;
    border-radius: 18px 18px 6px 18px;
    border: 1px dashed var(--line);
    background: transparent;
    color: var(--ink-soft);
  }
  .queued__text {
    margin: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 6;
    line-clamp: 6;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .queued__chips,
  .queued__images {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 6px;
  }
  .queued__chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
  }
  .queued__images img {
    width: 48px;
    height: 48px;
    object-fit: cover;
    border-radius: 8px;
    opacity: 0.7;
  }
  .queued__actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .queued__actions :global(.btn-icon) {
    width: 32px;
    height: 32px;
  }
  .queued__edits {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 85%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--ink-muted);
  }
  .queued__state {
    margin-right: 6px;
    font-size: 12px;
    color: var(--ink-muted);
  }
  .queued__held {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 8px;
    margin: 0;
    font-size: 13px;
    color: var(--ink-muted);
  }
</style>
