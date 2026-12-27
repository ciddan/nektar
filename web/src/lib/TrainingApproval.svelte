<script lang="ts">
  // Asks the user to approve the trainings a chat asked for: a pod rented for them, with the GPU
  // and the most it may cost, or a higher cap for the pod there is. Nothing is rented before.
  import { approveTrainings, rejectTrainings } from './api'
  import { loadForApproval, runpod } from './runpod.svelte'
  import {
    dollars,
    estimate,
    livePod,
    longest,
    roomyCap,
    stepsLeft,
    STOCK,
    timeText,
  } from './runpod-rental'
  import type { Training } from './server-types'
  import { watchTrainings } from './training-watch.svelte'

  let {
    ask,
    trainings,
    gpu,
    onsettled,
  }: {
    ask: string
    /** those that wait for it */
    trainings: Training[]
    /** the GPU the user asked for in the chat, by RunPod's id */
    gpu?: string
    /** they are approved, or not: the trainings as they are now */
    onsettled: (all: Training[]) => void
  } = $props()

  void loadForApproval()

  const rental = $derived(runpod.rental?.open ? runpod.rental : null)
  const offered = $derived(
    (runpod.status?.settings.gpus ?? []).flatMap(
      (id) => runpod.account?.gpus?.find((g) => g.id === id) ?? [],
    ),
  )
  /** the GPU chosen here; '': the first that is free */
  let picked = $state<string | null>(null)
  const chosen = $derived(picked ?? (offered.some((g) => g.id === gpu) ? gpu! : ''))
  const tried = $derived(chosen ? offered.filter((g) => g.id === chosen) : offered)
  /** what it costs by is the dearest it may be */
  const dearest = $derived(tried.toSorted((a, b) => b.price - a.price)[0])

  /** what the pod is to train: these, and what waits already */
  const steps = $derived(
    stepsLeft(
      runpod.trainings.filter(
        (t) => t.state !== 'asked' && !trainings.some((mine) => mine.id === t.id),
      ),
    ) + stepsLeft(trainings),
  )
  const likely = $derived.by(() => {
    const pod = rental && livePod(rental)
    const on = pod ?? (dearest && { gpu: dearest.id, price: dearest.price })
    if (!on) return undefined
    const pace = runpod.paces.find((p) => p.gpu === on.gpu)
    const more = estimate(steps, on.price, pace)
    return more && { ...more, cost: more.cost + (rental?.spent ?? 0) }
  })

  let typed = $state<number | null>(null)
  const least = $derived(rental?.cap_usd ?? 1)
  const cap = $derived.by(() => {
    if (typed !== null) return typed
    if (!rental) return runpod.status?.settings.cap_usd ?? 0
    return Math.max(rental.cap_usd, likely ? roomyCap(likely.cost) : 0)
  })
  const valid = $derived(Number.isInteger(cap) && cap >= least && cap <= 1000)
  const balance = $derived(runpod.account?.balance ?? null)

  let busy = $state(false)
  let problem = $state('')

  async function settle(how: () => Promise<Training[]>) {
    busy = true
    problem = ''
    try {
      onsettled(await how())
      void watchTrainings()
    } catch (error) {
      problem = error instanceof Error ? error.message : String(error)
    }
    busy = false
  }

  const approve = () =>
    settle(() =>
      approveTrainings(
        ask,
        rental
          ? cap > rental.cap_usd
            ? { cap_usd: cap }
            : {}
          : { rent: { gpus: tried.map(({ id, price }) => ({ id, price })), cap_usd: cap } },
      ),
    )
</script>

{#if !rental && !runpod.account}
  <p class="sub">Asking RunPod for its prices…</p>
{:else if !rental && !offered.length}
  <p class="problem">
    {runpod.account?.problems[0] ?? 'RunPod offers none of the GPUs in Settings now.'}
    <a href="#settings/runpod">RunPod in Settings</a>
  </p>
{:else}
  {#if !rental}
    <label class="ask__field">
      <span>GPU</span>
      <select class="select" value={chosen} disabled={busy} onchange={(e) => (picked = e.currentTarget.value)}>
        {#if offered.length > 1}<option value="">The first that is free of these {offered.length}</option>{/if}
        {#each offered as offer (offer.id)}
          <option value={offer.id}>{offer.name} · {dollars(offer.price)} an hour{STOCK[offer.stock] ? ` · ${STOCK[offer.stock]}` : ''}</option>
        {/each}
      </select>
    </label>
  {/if}
  <label class="ask__field">
    <span>{rental ? 'The pod may cost, in all' : 'It may cost'} $</span>
    <input
      class="input"
      type="number"
      min={least}
      max="1000"
      value={cap}
      disabled={busy}
      oninput={(e) => (typed = e.currentTarget.valueAsNumber)}
    />
  </label>
  <p class="sub">
    {#if rental}
      It costs {dollars(rental.spent)} so far, of at most {dollars(rental.cap_usd)}.
    {:else if dearest && valid}
      {tried.length > 1 ? 'At most ' : ''}{dollars(dearest.price)} an hour, so it ends after {longest(cap, dearest.price)}
      at the latest.
    {/if}
    {#if likely}
      All there is to train is likely to take {timeText(likely.ms)}{rental ? ' more' : ''}, and to cost about
      {dollars(likely.cost)}{rental ? ' in all' : ''}.
    {:else}
      How long the training takes isn't known yet, as none has run on this GPU.
    {/if}
  </p>
  {#if likely && valid && likely.cost > cap}
    <p class="notice">That is more than it may cost: what isn't trained by then waits for another pod.</p>
  {/if}
  <p class="notice">
    Nektar doesn't fetch what is trained yet. Download each LoRA from AI Toolkit's page: the pod ends {runpod.status
      ?.settings.idle_minutes ?? 10} minutes after its last training, and all on it is lost.
  </p>
  {#if balance !== null && balance < cap - (rental?.spent ?? 0)}
    <p class="notice">The RunPod account has {dollars(balance)} left, which is less.</p>
  {/if}
{/if}
<div class="row">
  <button
    class="sbtn sbtn--primary"
    disabled={busy || !valid || (!rental && !tried.length)}
    onclick={approve}>{rental ? 'Train on this pod' : 'Rent and train'}</button
  >
  <button class="sbtn" disabled={busy} onclick={() => settle(() => rejectTrainings(ask))}>Don't train</button>
</div>
{#if problem}<p class="problem" role="alert">{problem}</p>{/if}

<style>
  p {
    margin: 0;
  }
  .ask__field {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .ask__field .select {
    flex: 1;
    min-width: 0;
    max-width: 100%;
  }
  .ask__field .input {
    width: 90px;
  }
  .row {
    gap: 6px;
  }
</style>
