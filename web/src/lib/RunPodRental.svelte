<script lang="ts">
  // The GPU rented from RunPod now, in Settings' "RunPod": what it's doing, what it has cost, and
  // a button to end it. And pods there with Nektar's name that it doesn't know.
  import { endRental, loadRental, runpod } from './runpod.svelte'
  import { costText, dollars, livePod, rentalText } from './runpod-rental'

  /** how often the server is asked while there is one, in ms */
  const EVERY = 5000

  let confirming = $state(false)

  const rental = $derived(runpod.rental)
  const pod = $derived(rental && livePod(rental))
  const open = $derived(!!rental?.open)
  const strays = $derived(runpod.account?.strays ?? [])

  $effect(() => {
    if (!open) return
    const timer = setInterval(() => void loadRental(), EVERY)
    return () => clearInterval(timer)
  })

  async function end(id: string) {
    confirming = false
    await endRental(id)
  }
</script>

{#if rental?.open}
  <div class="rental" data-testid="rental">
    <div class="rental__head">
      <span class="status" data-ok={String(pod?.state === 'ready')}><i></i>{rentalText(rental)}</span>
      {#if !confirming && pod?.state !== 'ending'}
        <button class="sbtn" disabled={runpod.ending} onclick={() => (confirming = true)}>End</button>
      {/if}
    </div>
    <p class="sub">{costText(rental)}</p>
    {#if rental.trouble}<p class="serve-problem">{rental.trouble}</p>{/if}
    {#if confirming}
      <div class="row">
        <span class="sub">End it? What is on the pod and not fetched yet is lost.</span>
        <button class="sbtn" disabled={runpod.ending} onclick={() => end(rental.id)}>End the pod</button>
        <button class="sbtn" onclick={() => (confirming = false)}>Cancel</button>
      </div>
    {/if}
  </div>
{:else if rental}
  <p class="sub rental__last" data-testid="rental">The last pod cost about {dollars(rental.spent)}. {rental.why}</p>
{/if}
{#each strays as name (name)}
  <p class="serve-problem">
    RunPod has a pod named {name} that this Nektar doesn't know. It may cost money: if it isn't in use elsewhere, end
    it on RunPod's page.
  </p>
{/each}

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
  .rental p,
  .rental__last {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
