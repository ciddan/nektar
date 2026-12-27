<script lang="ts">
  // The GPU rented from RunPod now, in Settings' "RunPod": what it's doing, what it has cost, and
  // a button to end it; AI Toolkit's own page there, with its password; and what is trained. And
  // pods there with Nektar's name that it doesn't know.
  import CopyButton from './CopyButton.svelte'
  import { endRental, loadRental, runpod, stopTraining } from './runpod.svelte'
  import {
    costText,
    dollars,
    isLive,
    livePod,
    rentalText,
    shownTrainings,
    trainingText,
  } from './runpod-rental'

  /** how often the server is asked while there is one, in ms */
  const EVERY = 5000

  let confirming = $state(false)

  const rental = $derived(runpod.rental)
  const pod = $derived(rental && livePod(rental))
  const open = $derived(!!rental?.open)
  const trains = $derived(runpod.trainings.some((training) => training.state === 'training'))
  const trainings = $derived(shownTrainings(runpod.trainings))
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
      <span class="status" data-ok={String(pod?.state === 'ready')}><i></i>{rentalText(rental, trains)}</span>
      {#if !confirming && pod?.state !== 'ending'}
        <button class="sbtn" disabled={runpod.ending} onclick={() => (confirming = true)}>End</button>
      {/if}
    </div>
    <p class="sub">{costText(rental)}</p>
    {#if pod?.toolkit}
      <p class="sub">
        <a href={pod.toolkit.address} target="_blank" rel="noopener noreferrer">AI Toolkit's own page</a> asks for this
        password:
      </p>
      <div class="password">
        <code>{pod.toolkit.password}</code>
        <CopyButton text={pod.toolkit.password} title="Copy the password" />
      </div>
    {/if}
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
{#if trainings.length}
  <ul class="trainings" aria-label="Trainings">
    {#each trainings as training (training.id)}
      <li>
        <span class="training__name">{training.name}</span>
        <span class="sub">{trainingText(training)}</span>
        {#if isLive(training) && !training.stopping}
          <button class="sbtn" aria-label="Stop {training.name}" onclick={() => stopTraining(training.id)}>Stop</button>
        {/if}
      </li>
    {/each}
  </ul>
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
  .password {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .password code {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .trainings {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .trainings li {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .training__name {
    font-weight: 500;
  }
  .trainings .sub {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>
