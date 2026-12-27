<script lang="ts">
  // Trainings, each with how far it is, a button to stop it, and what it made.
  import { runpod, stopTraining } from './runpod.svelte'
  import { aheadOf, isLive, trainingText } from './runpod-rental'
  import type { Training } from './server-types'
  import TrainingFiles from './TrainingFiles.svelte'
  import { byteSize } from './util'

  let { trainings }: { trainings: Training[] } = $props()

  /** those whose files are shown, by id */
  let open = $state<string[]>([])
  const toggle = (id: string) =>
    (open = open.includes(id) ? open.filter((one) => one !== id) : [...open, id])
</script>

<ul class="trainings" aria-label="Trainings">
  {#each trainings as training (training.id)}
    <li>
      <div class="training__line">
        <div class="training__text">
          <span class="training__name">{training.name}</span>
          <span class="sub">{trainingText(training, aheadOf(training, runpod.trainings, runpod.rental))}</span>
        </div>
        <div class="training__buttons">
          {#if isLive(training) && training.state !== 'asked' && !training.stopping}
            <button class="sbtn" aria-label="Stop {training.name}" onclick={() => stopTraining(training.id)}>Stop</button>
          {/if}
          {#if training.bytes}
            <button
              class="sbtn"
              aria-expanded={open.includes(training.id)}
              aria-label="Files of {training.name}"
              onclick={() => toggle(training.id)}>Files · {byteSize(training.bytes)}</button
            >
          {/if}
        </div>
      </div>
      {#if training.bytes && open.includes(training.id)}
        <TrainingFiles id={training.id} name={training.name} />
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
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
  }
  /* the buttons go under the text where there is no room for both, as on a phone */
  .training__line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 8px;
  }
  .training__text {
    display: flex;
    flex: 1 1 240px;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 8px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .training__name {
    font-weight: 500;
  }
  .training__buttons {
    display: flex;
    gap: 8px;
  }
  .training__buttons .sbtn {
    white-space: nowrap;
  }
</style>
