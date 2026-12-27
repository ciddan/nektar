<script lang="ts">
  // Trainings, each with how far it is and a button to stop it.
  import { stopTraining } from './runpod.svelte'
  import { isLive, trainingText } from './runpod-rental'
  import type { Training } from './server-types'

  let { trainings }: { trainings: Training[] } = $props()
</script>

<ul class="trainings" aria-label="Trainings">
  {#each trainings as training (training.id)}
    <li>
      <span class="training__name">{training.name}</span>
      <span class="sub">{trainingText(training)}</span>
      {#if isLive(training) && training.state !== 'asked' && !training.stopping}
        <button class="sbtn" aria-label="Stop {training.name}" onclick={() => stopTraining(training.id)}>Stop</button>
      {/if}
    </li>
  {/each}
</ul>

<style>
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
    overflow-wrap: anywhere;
  }
  .trainings .sub {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>
