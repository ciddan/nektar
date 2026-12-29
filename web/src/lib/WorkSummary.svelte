<script lang="ts">
  // A reply's work in a line: how long it took, and how many rounds, steps and characters of
  // thought it came to. Its head has it (WorkPanel.svelte), and the end of a reply whose work is
  // between its text. A stretch of the work says only what it holds.
  import { took, type WorkCounts } from './turn-work'
  import { nf } from './util'

  let {
    counts,
    turn,
  }: {
    counts: WorkCounts
    /** the counts are the whole turn's: whether it goes on, and the seconds it has taken, if known */
    turn?: { working: boolean; seconds: number | null }
  } = $props()

  const steps = $derived(`${counts.steps} ${counts.steps === 1 ? 'step' : 'steps'}`)
</script>

{#if turn}
  <span>
    {turn.working ? 'Working' : 'Worked'}{#if turn.seconds !== null}{' for '}<b>{took(turn.seconds)}</b>{/if}
  </span>
  {#if counts.rounds > 1}<span>{counts.rounds} rounds</span>{/if}
{/if}
{#if counts.steps}<span>{steps}</span>{/if}
{#if counts.failed}<span class="failed">{counts.failed} failed</span>{/if}
{#if counts.thought && !turn}
  <span><b>{nf(counts.thought)}</b> characters of thought</span>
{:else if counts.thought && !turn?.working}
  <span>{nf(counts.thought)} characters of thought</span>
{/if}

<style>
  b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .failed {
    color: var(--del);
    font-weight: 600;
  }
</style>
