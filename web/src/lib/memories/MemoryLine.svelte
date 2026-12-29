<script lang="ts">
  // A reply's step with the memories: what the model remembered, updated or forgot, with Undo, or
  // what it read or searched for. One that waits for the user has a card under the reply instead
  // (MemoryCards.svelte).
  import { memories, readChange, undoChange } from '../memories.svelte'
  import type { MemoryStep } from '../server-types'
  import StepLine from '../StepLine.svelte'
  import { nf, errorMessage } from '../util'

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
      problem = errorMessage(error)
    }
    busy = false
  }
</script>

{#snippet undoIt()}
  {#if done && !live && change?.state === 'made'}
    <button class="undo" disabled={busy} aria-label="Undo: {said} {what ?? ''}" onclick={undo}>Undo</button>
  {/if}
{/snippet}

<StepLine
  state={step.state}
  icon={step.did === 'find' ? 'search' : 'mem'}
  err={step.err ?? 'it failed'}
  lines
  {how}
  end={undoIt}
>
  <span title={what}>{said}{#if what}{step.did === 'find' || step.did === 'read' ? ' ' : ': '}<b>{what}</b>{/if}</span>
</StepLine>
{#if problem}<p class="problem" role="alert">{problem}</p>{/if}

<style>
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
