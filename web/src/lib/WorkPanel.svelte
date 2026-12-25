<script lang="ts">
  // A reply's work, in one panel above its answer: each round as it was done, what the model
  // thought, what it said, then the steps it took. Its head says how long it took, how many
  // steps, how many failed, with a mark for each step. While the reply is written the panel is
  // open, follows its newest line in a box of its own height, and its foot says what the model
  // does now; once written it closes to its head, unless a step still goes on (a picture made in
  // the background). A map is drawn under the panel (AssistantMessage.svelte), with a line here.
  //
  // With the work drawn between the text (settings.workView), a panel holds one stretch of it,
  // and the reply has one between each two texts: the one being written heads with the whole
  // turn's time and counts, the others with what they hold.
  import { chat } from './chat.svelte'
  import type { Msg } from './convs.svelte'
  import { FollowEnd } from './follow-end.svelte'
  import Icon from './Icon.svelte'
  import Markdown from './Markdown.svelte'
  import { opens } from './opens'
  import { clock } from './turn-clock.svelte'
  import {
    allSteps,
    phaseSaid,
    stepDetail,
    stepGoes,
    thoughtLength,
    took,
    type WorkRound,
  } from './turn-work'
  import TurnStep from './TurnStep.svelte'
  import WorkThought from './WorkThought.svelte'
  import { nf } from './util'

  let {
    msg,
    work,
    turn,
    streaming,
  }: {
    msg: Msg
    /** the rounds the panel holds */
    work: WorkRound[]
    /** all the turn's rounds, when the panel holds one stretch of them */
    turn?: WorkRound[]
    /** the panel is being written: the reply is, and this is its newest stretch */
    streaming: boolean
  } = $props()

  const steps = $derived(allSteps(work))
  const failed = $derived(steps.filter(({ step }) => stepGoes(step) === 'err').length)
  const thought = $derived(thoughtLength(work))
  /** the whole turn's counts, for the head */
  const whole = $derived(turn ?? work)
  const wholeSteps = $derived(allSteps(whole))
  const wholeFailed = $derived(wholeSteps.filter(({ step }) => stepGoes(step) === 'err').length)
  const rounds = $derived(whole.filter((r) => r.steps.length).length)
  /** the head says what this stretch holds, not the turn */
  const ownHead = $derived(!!turn && !streaming)
  /** a step goes on: the reply is written, or a picture is made in the background */
  const busy = $derived(streaming || steps.some(({ step }) => stepGoes(step) === 'going'))
  /** the step going on now, the newest, for the foot */
  const going = $derived(steps.findLast(({ step }) => stepGoes(step) === 'going')?.step)

  /** opened or closed by the user; until then, open while a step goes on */
  let chosen = $state<boolean | null>(null)
  const open = $derived(chosen ?? busy)

  function ontoggle(e: Event) {
    const isOpen = (e.currentTarget as HTMLDetailsElement).open
    if (isOpen !== open) chosen = isOpen
  }

  // the time it has worked: ticking while it's written, as the server measured it once written
  let now = $state(performance.now())
  $effect(() => {
    if (!streaming) return
    now = performance.now()
    const tick = setInterval(() => (now = performance.now()), 1000)
    return () => clearInterval(tick)
  })
  const seconds = $derived(
    streaming ? (clock.started ? (now - clock.started) / 1000 : null) : (msg.stats?.took ?? null),
  )

  // while written, the box follows its newest line until the reader scrolls it; once written,
  // it opens at its start
  const tail = new FollowEnd()
  $effect.pre(() => {
    if (!streaming) tail.letGo()
  })
  $effect(() => {
    void msg.content.length
    void msg.reasoning?.length
    void steps.length
    if (streaming) tail.grew()
  })

  const lastRound = $derived(work.length - 1)
</script>

<details class="work" class:busy class:stretch={!!turn} {@attach opens(() => open)} {ontoggle}>
  <summary class="work__head">
    {#if streaming}
      <span class="dots live"><i></i><i></i><i></i></span>
    {:else if ownHead && !steps.length}
      <Icon name="bulb" size="sm" />
    {:else}
      <Icon name="layers" size="sm" />
    {/if}
    {#if ownHead}
      {#if steps.length}
        <span>{steps.length} {steps.length === 1 ? 'step' : 'steps'}</span>
        {#if failed}<span class="failed">{failed} failed</span>{/if}
      {/if}
      {#if thought}<span><b>{nf(thought)}</b> characters of thought</span>{/if}
    {:else}
      <span>
        {streaming ? 'Working' : 'Worked'}{#if seconds !== null}{' for '}<b>{took(seconds)}</b>{/if}
      </span>
      {#if rounds > 1}<span>{rounds} rounds</span>{/if}
      {#if wholeSteps.length}
        <span>{wholeSteps.length} {wholeSteps.length === 1 ? 'step' : 'steps'}</span>
      {/if}
      {#if wholeFailed}<span class="failed">{wholeFailed} failed</span>{/if}
      {#if thought && !streaming}<span>{nf(thought)} characters of thought</span>{/if}
    {/if}
    <span class="pips" aria-hidden="true">
      {#each steps as { step, at } (at)}<i class="is-{stepGoes(step)}"></i>{/each}
    </span>
    <Icon name="chev" size="sm" />
  </summary>

  <div class="work__body" {@attach tail.attach}>
    <div class="work__rounds">
      {#each work as round, r (r)}
        <div class="round">
          {#if round.thought}
            <WorkThought
              text={round.thought}
              live={streaming && r === lastRound && !round.said && !round.steps.length}
            />
          {/if}
          {#if round.said}
            <div class="said">
              <Markdown text={round.said} sources={msg.sources} />
            </div>
          {/if}
          {#if round.steps.length}
            <div class="steps">
              {#each round.steps as { step, at } (at)}
                {#if step.kind === 'map'}
                  <!-- the map itself is under the panel -->
                  <div class="maprow is-{step.state}">
                    <Icon name="map" size="sm" />
                    <span>
                      {step.state === 'run'
                        ? 'Finds places for a map'
                        : step.state === 'err'
                          ? "Couldn't show a map"
                          : `Showed a map of ${step.places.length} ${step.places.length === 1 ? 'place' : 'places'}`}
                    </span>
                  </div>
                {:else}
                  <TurnStep {step} {at} reply={msg} live={streaming} />
                {/if}
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  </div>

  {#if streaming}
    <div class="work__now" role="status">
      <span class="dots"><i></i><i></i><i></i></span>
      <span class="now-said">{phaseSaid(chat.phase)}</span>
      {#if going && stepDetail(going)}
        <code>{stepDetail(going)}</code>
      {/if}
    </div>
  {/if}
</details>

<style>
  .work {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
    overflow: hidden;
  }
  .work__head {
    list-style: none;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 10px;
    padding: 10px 14px;
    cursor: pointer;
    user-select: none;
    -webkit-user-select: none;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .work__head::-webkit-details-marker {
    display: none;
  }
  .work__head:hover {
    color: var(--ink);
  }
  .work__head b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .failed {
    color: var(--del);
    font-weight: 600;
  }
  .live {
    color: var(--accent);
  }
  /* a mark for each step, at the end of the head: grey done, red failed, orange going */
  .pips {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 3px;
    margin-left: auto;
    max-width: 50%;
    justify-content: flex-end;
  }
  .pips i {
    width: 7px;
    height: 7px;
    border-radius: 2px;
    background: color-mix(in srgb, var(--ink-muted) 55%, transparent);
  }
  .pips i.is-err {
    background: var(--del);
  }
  .pips i.is-stopped {
    background: var(--warn-text);
  }
  .pips i.is-going {
    background: var(--accent);
    animation: dot 1s infinite;
  }
  @media (prefers-reduced-motion: reduce) {
    .pips i.is-going {
      animation: none;
    }
  }
  /* the chevron, last: right while closed, down when open */
  .work__head > :global(.ic:last-child) {
    flex: none;
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .work[open] > .work__head > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .work__head > :global(.ic:last-child) {
      transition: none;
    }
  }

  /* one stretch of the work, between two texts: lighter, and its box lower */
  .work.stretch {
    border-radius: 12px;
  }
  .work.stretch > .work__head {
    padding: 7px 12px;
    font-size: 12.5px;
  }
  .work.stretch .work__body {
    max-height: min(18rem, 45vh);
  }
  .work.stretch .work__rounds {
    padding: 10px 12px 12px;
  }
  .work__body {
    max-height: min(26rem, 55vh);
    overflow-y: auto;
    overscroll-behavior: contain;
    scrollbar-width: thin;
    border-top: 1px solid var(--line-soft);
  }
  .work__rounds {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 12px 14px 14px;
  }
  .round {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  /* what the model said between its steps: smaller than the answer */
  .said {
    font-size: 14px;
    color: var(--ink-soft);
  }
  .said :global(.md) {
    gap: 8px;
    line-height: 1.6;
  }
  /* the round's steps, on a line of their own down the left, each a row without its card */
  .steps {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-left: 6px;
    padding-left: 10px;
    border-left: 2px solid var(--line-soft);
    min-width: 0;
  }
  .steps > :global(:is(.run, .install, .img)) {
    border: 0;
    border-radius: 0;
    background: none;
  }
  .steps :global(:is(.run, .install, .img) summary) {
    padding: 4px 0;
  }
  .steps > :global(.wstep) {
    padding: 4px 0;
  }
  .maprow {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .maprow.is-err {
    color: var(--del);
  }

  /* what the model does now, under the box */
  .work__now {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    padding: 8px 14px;
    border-top: 1px solid var(--line-soft);
    background: var(--surface-2);
    font-size: 13px;
    color: var(--ink-soft);
  }
  .work__now .dots {
    color: var(--accent);
  }
  .now-said {
    flex: none;
    user-select: none;
    -webkit-user-select: none;
    white-space: nowrap;
  }
  .work__now code {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--mono);
    font-size: 11.5px;
    color: var(--ink-muted);
  }
</style>
