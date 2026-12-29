<script lang="ts">
  // Lets the pod there is cost more than the user approved at first.
  import { raiseCap, runpod } from './runpod.svelte'
  import { dollars, estimate, livePod, roomyCap } from './runpod-rental'
  import type { RunPodRental } from './server-types'
  import { errorMessage } from './util'

  let { rental }: { rental: RunPodRental } = $props()

  /** half as much again as all is likely to cost, or as it may cost now */
  const suggested = $derived.by(() => {
    const pod = livePod(rental)
    const pace = runpod.paces.find((p) => p.gpu === pod?.gpu)
    // those that wait for the user's approval have a card of their own
    const queue = runpod.trainings.filter((t) => t.state !== 'asked')
    const more = pod && estimate(queue, pod.price, pace, pod.state !== 'ready')
    const likely = more ? roomyCap(rental.spent + more.cost) : 0
    return likely > rental.cap_usd ? likely : roomyCap(rental.cap_usd)
  })
  let typed = $state<number | null>(null)
  const cap = $derived(typed ?? suggested)
  const valid = $derived(Number.isInteger(cap) && cap > rental.cap_usd && cap <= 1000)
  let busy = $state(false)
  let problem = $state('')

  async function raise() {
    busy = true
    problem = ''
    try {
      await raiseCap(rental.id, cap)
      typed = null
    } catch (error) {
      problem = errorMessage(error)
    }
    busy = false
  }
</script>

<div class="raise">
  <label
    >Let it cost up to $<input
      class="input"
      type="number"
      min={rental.cap_usd + 1}
      max="1000"
      value={cap}
      disabled={busy}
      oninput={(e) => (typed = e.currentTarget.valueAsNumber)}
    /></label
  >
  <button class="sbtn" disabled={busy || !valid} onclick={raise}>Raise the cap</button>
  <small>{dollars(rental.cap_usd)} now</small>
</div>
{#if problem}<p class="problem" role="alert">{problem}</p>{/if}

<style>
  .raise {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .raise .input {
    width: 80px;
    margin-left: 2px;
  }
  .raise small {
    color: var(--ink-muted);
  }
  .problem {
    margin: 0;
  }
</style>
