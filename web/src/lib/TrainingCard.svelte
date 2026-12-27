<script lang="ts">
  // Under a reply that asked to train LoRAs, or looked at how they go: what is trained, with the
  // approval it waits for, and the pod it runs on.
  import { trainings as readTrainings } from './api'
  import Icon from './Icon.svelte'
  import PodBox from './PodBox.svelte'
  import { runpod } from './runpod.svelte'
  import { dollars, isLive, shownTrainings } from './runpod-rental'
  import type { Training, TrainingStep } from './server-types'
  import TrainingApproval from './TrainingApproval.svelte'
  import TrainingList from './TrainingList.svelte'
  import { watchTrainings } from './training-watch.svelte'

  let { step }: { step: TrainingStep } = $props()

  /** the ask's trainings as read, for one older than the latest the page has */
  let read = $state<Training[]>([])
  const latest = $derived(runpod.trainings.filter((t) => t.ask === step.ask))
  const mine = $derived(
    step.ask ? (latest.length ? latest : read).toReversed() : shownTrainings(runpod.trainings),
  )
  const rental = $derived(runpod.rental?.open ? runpod.rental : null)
  /** those that wait for the user: not approved yet, or left when their pod was over */
  const waiting = $derived(
    step.ask ? mine.filter((t) => t.state === 'asked' || (!rental && t.state === 'waiting')) : [],
  )
  /** the pod is these trainings' too */
  const onPod = $derived(
    !!rental &&
      (!step.ask ||
        mine.some(
          (t) =>
            (isLive(t) && t.state !== 'asked') ||
            (t.ended ?? 0) > (rental.pods.at(0)?.created ?? Infinity),
        )),
  )
  const badge = $derived(
    waiting.length ? 'Waiting for you' : mine.some(isLive) ? 'Under way' : mine.length ? 'Over' : '',
  )
  const names = $derived(step.jobs.map((job) => job.name).join(', '))
  /** what was changed in the configs, for the user to see before they approve */
  const changed = $derived([
    ...Object.entries(step.overrides).map(([path, value]) => ({ path, value, of: '' })),
    ...step.jobs.flatMap((job) =>
      Object.entries(job.overrides).map(([path, value]) => ({ path, value, of: job.name })),
    ),
    ...step.jobs
      .filter((job) => job.keep_optimizer)
      .map((job) => ({ path: 'keep_optimizer', value: true, of: job.name })),
  ])
  const pictures = $derived(step.jobs.map((job) => `${job.pictures} for ${job.name}`).join(', '))

  void watchTrainings()

  $effect(() => {
    if (!step.ask || latest.length) return
    readTrainings(step.ask)
      .then((all) => (read = all))
      .catch(() => {}) // the names are on the card all the same
  })

  function settled(all: Training[]) {
    runpod.trainings = all
    read = all.filter((t) => t.ask === step.ask)
  }
</script>

<article class="training" class:is-waiting={waiting.length} aria-label="Training {names || 'LoRAs'}">
  <div class="training__head">
    <Icon name="layers" size="sm" />
    <span>{step.ask ? 'Train' : 'LoRA training'} <b>{names}</b></span>
    {#if badge}<span class="badge" class:badge--plain={!waiting.length}>{badge}</span>{/if}
  </div>
  {#if waiting.length}
    <p class="sub">Pictures: {pictures}</p>
    {#if changed.length}
      <ul class="training__changes">
        {#each changed as { path, value, of } (`${of} ${path}`)}
          <li><code>{path}</code> {JSON.stringify(value)}{#if of}{' '}<small>for {of}</small>{/if}</li>
        {/each}
      </ul>
    {/if}
  {/if}
  {#if mine.length}<TrainingList trainings={mine} />{/if}
  {#if waiting.length && step.ask}
    <TrainingApproval ask={step.ask} trainings={waiting} gpu={step.gpu} onsettled={settled} />
  {/if}
  {#if step.joined && rental && mine.some(isLive)}
    <p class="sub">
      Added to the pod you approved, without asking: {mine.length > 1 ? 'they fit' : 'it fits'} under its cap of {dollars(
        rental.cap_usd,
      )}.
    </p>
  {/if}
  {#if rental && onPod}
    <PodBox {rental} />
  {:else if !step.ask && runpod.rental}
    <p class="sub">The last pod cost about {dollars(runpod.rental.spent)}. {runpod.rental.why}</p>
  {/if}
  {#if runpod.error}<p class="problem" role="alert">{runpod.error}</p>{/if}
</article>

<style>
  .training {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    margin: 8px 0;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 13px;
  }
  .training.is-waiting {
    border-color: var(--accent);
  }
  .training p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .training__head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .training__head span:first-of-type {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .training__head .badge {
    margin-left: auto;
    flex: none;
  }
  .training__changes {
    display: grid;
    gap: 3px;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-wrap: anywhere;
  }
</style>
