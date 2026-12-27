<script lang="ts">
  // The GPU rented from RunPod now, in Settings' "RunPod", or what the last one cost; what is
  // trained; and pods there with Nektar's name that it doesn't know.
  import PodBox from './PodBox.svelte'
  import { runpod } from './runpod.svelte'
  import { dollars, shownTrainings } from './runpod-rental'
  import TrainingList from './TrainingList.svelte'
  import { watchTrainings } from './training-watch.svelte'

  const rental = $derived(runpod.rental)
  const trainings = $derived(shownTrainings(runpod.trainings, 3, true))
  const strays = $derived(runpod.account?.strays ?? [])

  void watchTrainings()
</script>

{#if rental?.open}
  <PodBox {rental} />
{:else if rental}
  <p class="sub rental__last" data-testid="rental">The last pod cost about {dollars(rental.spent)}. {rental.why}</p>
{/if}
{#if trainings.length}
  <TrainingList {trainings} />
{/if}
{#each strays as name (name)}
  <p class="serve-problem">
    RunPod has a pod named {name} that this Nektar doesn't know. It may cost money: if it isn't in use elsewhere, end
    it on RunPod's page.
  </p>
{/each}

<style>
  .rental__last {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
