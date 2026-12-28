<script lang="ts">
  // Something the model asked to remember, change or forget, which waits for the user: they save it,
  // edit it first, or discard it, and nothing is saved until they do. MemoryCards.svelte lists them.
  import Icon from '../Icon.svelte'
  import { approveChange, discardChange, placeName, reason } from '../memories.svelte'
  import type { MemoryChange } from '../server-types'
  import MemoryEditor from './MemoryEditor.svelte'

  let { change }: { change: MemoryChange } = $props()

  let editing = $state(false)
  let busy = $state(false)
  let problem = $state<string | null>(null)

  const pending = $derived(change.state === 'pending')
  const text = $derived(change.after ?? change.before)

  const ASKS = {
    add: 'Asks to remember',
    update: 'Asks to change a memory',
    forget: 'Asks to forget',
  } as const
  const STATES = {
    pending: 'Waiting for you',
    made: 'Saved',
    approved: 'Saved',
    discarded: 'Discarded',
    undone: 'Undone',
  } as const
  const stands = $derived(
    change.state === 'approved' && change.action === 'forget' ? 'Forgotten' : STATES[change.state],
  )

  async function settle(work: () => Promise<void>) {
    busy = true
    problem = null
    try {
      await work()
    } catch (error) {
      problem = `It didn’t work. ${reason(error)}`.trim()
    }
    busy = false
  }
</script>

<article class="memory" class:is-pending={pending} aria-label="{ASKS[change.action]}: {text?.line ?? ''}">
  <div class="memory__head">
    <Icon name="mem" size="sm" />
    <span>{ASKS[change.action]}</span>
    <span class="badge" class:badge--plain={!pending}>{stands}</span>
  </div>
  {#if editing && change.after}
    <MemoryEditor
      memory={change.after}
      save="Save"
      onsave={(edited) => approveChange(change.id, edited)}
      onclose={() => (editing = false)}
    />
  {:else}
    {#if change.action === 'update' && change.before && change.before.line !== text?.line}
      <p class="was">{change.before.line}</p>
    {/if}
    {#if text}
      <p class="memory__line">{text.line}</p>
      {#if change.action !== 'forget' && text.details}
        <p class="memory__details">{text.details}</p>
      {/if}
      <p class="memory__place">
        {#if change.action === 'update' && change.before && change.before.project_id !== text.project_id}
          {placeName(change.before.project_id)} →
        {/if}
        {placeName(text.project_id)}
      </p>
    {/if}
    {#if pending}
      <div class="row memory__actions">
        <button
          class="sbtn sbtn--primary"
          disabled={busy}
          onclick={() => settle(() => approveChange(change.id))}
          ><Icon name="check" size="sm" />{change.action === 'forget' ? 'Forget it' : 'Save'}</button
        >
        {#if change.after}
          <button class="sbtn" disabled={busy} onclick={() => (editing = true)}>Edit</button>
        {/if}
        <button class="sbtn" disabled={busy} onclick={() => settle(() => discardChange(change.id))}
          >Discard</button
        >
      </div>
    {/if}
  {/if}
  {#if problem}<p class="memory__problem" role="alert">{problem}</p>{/if}
</article>

<style>
  .memory {
    display: grid;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 13px;
  }
  .memory.is-pending {
    border-color: var(--accent);
  }
  .memory__head {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--ink-muted);
  }
  .memory__head .badge {
    margin-left: auto;
    flex: none;
  }
  .memory p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .memory__line {
    color: var(--ink);
    font-size: 14px;
  }
  .memory__details {
    max-height: 200px;
    overflow-y: auto;
    color: var(--ink-soft);
    white-space: pre-wrap;
  }
  .memory__place {
    color: var(--ink-muted);
    font-size: 12px;
  }
  .was {
    color: var(--del);
    text-decoration: line-through;
  }
  .memory__actions {
    gap: 6px;
  }
  .memory__problem {
    color: var(--warn-text);
  }
</style>
