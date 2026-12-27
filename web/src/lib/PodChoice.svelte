<script lang="ts">
  // A pod is stopped with files on it that Nektar couldn't fetch by itself: the user has it try
  // again, for a little more money, or gives them up.
  import { endRental, fetchAgain, runpod } from './runpod.svelte'
  import { capToFetch, dollars } from './runpod-rental'
  import type { RunPodRental } from './server-types'

  let { rental }: { rental: RunPodRental } = $props()

  let confirming = $state(false)
  const cap = $derived(capToFetch(rental))
</script>

{#if confirming}
  <div class="row">
    <span class="sub">Delete the pod? The files on it are lost.</span>
    <button class="sbtn" disabled={runpod.ending} onclick={() => endRental(rental.id, true)}>Delete it</button>
    <button class="sbtn" onclick={() => (confirming = false)}>Cancel</button>
  </div>
{:else}
  <div class="row">
    <button class="sbtn sbtn--primary" disabled={runpod.ending} onclick={() => fetchAgain(rental.id, cap)}
      >Start it and fetch them{#if cap}, for at most {dollars(cap)} in all{/if}</button
    >
    <button class="sbtn" disabled={runpod.ending} onclick={() => (confirming = true)}>End it without them…</button>
  </div>
{/if}

<style>
  .row {
    flex-wrap: wrap;
  }
</style>
