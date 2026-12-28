<script lang="ts">
  // A reply's step with the memories: what the model remembered, updated or forgot, with Undo, or
  // what it read or searched for. One that waits for the user has a card under the reply instead
  // (MemoryCards.svelte).
  import Icon from '../Icon.svelte'
  import { memories, readChange, reason, undoChange } from '../memories.svelte'
  import type { MemoryStep } from '../server-types'
  import { nf } from '../util'

  let { step, live }: { step: MemoryStep; live: boolean } = $props()

  let busy = $state(false)
  let problem = $state<string | null>(null)

  const done = $derived(step.state === 'ok' && !!step.change)
  $effect(() => {
    if (done && step.change) void readChange(step.change)
  })
  const change = $derived(step.change ? memories.changes[step.change] : null)
  /** what each did, and what it asked for when it waits for the user */
  const DID = {
    add: ['Remembered', 'Asks to remember'],
    update: ['Updated', 'Asks to update'],
    forget: ['Forgot', 'Asks to forget'],
    read: ['Reads the memory', ''],
    find: ['Searches the memories for', ''],
  } as const

  const said = $derived(DID[step.did][step.waits ? 1 : 0])
  const what = $derived(step.did === 'find' ? step.query : step.line)

  const how = $derived.by(() => {
    if (step.state === 'err') return step.err ?? 'it failed'
    if (step.did === 'find') return `${nf(step.found ?? 0)} found`
    if (change?.state === 'undone') return 'undone'
    if (change?.state === 'discarded') return 'discarded'
    if (change?.state === 'approved') return step.did === 'forget' ? 'forgotten' : 'saved'
    if (step.waits) return 'waits for you'
    return step.place ? `in ${step.place}` : ''
  })

  async function undo() {
    if (!step.change) return
    busy = true
    problem = null
    try {
      await undoChange(step.change)
    } catch (error) {
      problem = reason(error)
    }
    busy = false
  }
</script>

<div class="wstep is-{step.state}">
  <Icon name={step.did === 'find' ? 'search' : 'mem'} size="sm" />
  <span title={what}>{said}{#if what}{step.did === 'find' || step.did === 'read' ? ' ' : ': '}<b>{what}</b>{/if}</span>
  <small>{how}</small>
  {#if done && !live && change?.state === 'made'}
    <button class="undo" disabled={busy} aria-label="Undo: {said} {what ?? ''}" onclick={undo}>Undo</button>
  {/if}
</div>
{#if problem}<p class="problem" role="alert">{problem}</p>{/if}

<style>
  .wstep {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .wstep span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .wstep b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .wstep small {
    margin-left: auto;
    flex: none;
    font-size: 11.5px;
  }
  /* a refusal takes the line below, as long as it is */
  .wstep.is-err {
    flex-wrap: wrap;
    row-gap: 2px;
  }
  .wstep.is-err span {
    flex: 1 1 0;
  }
  .wstep.is-err small {
    flex: 1 1 100%;
    margin-left: 24px;
    color: var(--del);
    white-space: pre-line;
  }
  .undo {
    flex: none;
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }
  .undo:hover {
    text-decoration: underline;
  }
  .problem {
    margin: 0 0 0 24px;
    font-size: 12px;
    color: var(--warn-text);
  }
</style>
