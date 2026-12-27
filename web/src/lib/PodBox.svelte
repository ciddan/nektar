<script lang="ts">
  // The GPU rented from RunPod now: what it's doing, what it has cost and may cost, AI Toolkit's
  // own page there, what is fetched from it, and a button to end it.
  import PodChoice from './PodChoice.svelte'
  import RaiseCap from './RaiseCap.svelte'
  import { endRental, runpod } from './runpod.svelte'
  import { costText, fetchingText, livePod, rentalText } from './runpod-rental'
  import type { RunPodRental } from './server-types'
  import ToolkitAccess from './ToolkitAccess.svelte'

  let { rental }: { rental: RunPodRental } = $props()

  let confirming = $state(false)
  let raising = $state(false)
  const pod = $derived(livePod(rental))
  const trains = $derived(runpod.trainings.some((training) => training.state === 'training'))

  async function end() {
    confirming = false
    await endRental(rental.id)
  }
</script>

<div class="rental" data-testid="rental">
  <div class="rental__head">
    <span class="status" data-ok={String(pod?.state === 'ready')}><i></i>{rentalText(rental, trains)}</span>
    {#if !confirming && pod?.state !== 'ending'}
      <button class="sbtn" disabled={runpod.ending} onclick={() => (confirming = true)}>End</button>
    {/if}
  </div>
  <p class="sub">
    {costText(rental)}{#if !raising && pod?.state !== 'ending'}{' · '}<button
        class="linklike"
        onclick={() => (raising = true)}>Raise the cap…</button
      >{/if}
  </p>
  {#if raising}<RaiseCap {rental} />{/if}
  {#if pod?.fetching}<p class="sub">{fetchingText(pod.fetching)}</p>{/if}
  {#if pod?.toolkit}<ToolkitAccess address={pod.toolkit.address} password={pod.toolkit.password} />{/if}
  {#if rental.trouble}<p class="problem">{rental.trouble}</p>{/if}
  {#if rental.stuck}
    <PodChoice {rental} />
  {:else if confirming}
    <div class="row">
      <span class="sub">End it? What was trained so far is fetched first; what isn't done waits for another pod.</span>
      <button class="sbtn" disabled={runpod.ending} onclick={end}>End the pod</button>
      <button class="sbtn" onclick={() => (confirming = false)}>Cancel</button>
    </div>
  {/if}
</div>

<style>
  .rental {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  .rental__head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .rental p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .linklike {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    cursor: pointer;
  }
</style>
