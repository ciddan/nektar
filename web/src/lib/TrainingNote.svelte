<script lang="ts">
  // A note from Nektar in the chat, not a message of the user's: news of LoRAs being trained. That
  // the pod is up, with how to connect to it; that a training is at a checkpoint, or
  // over, with what it made;
  // that the pod is about to reach its cap, with a button to raise it; that it is stopped with files
  // on it, with what can be done; or that it is over.
  import type { Msg } from './convs.svelte'
  import Icon from './Icon.svelte'
  import RaiseCap from './RaiseCap.svelte'
  import { goToStep } from './reveal'
  import { runpod } from './runpod.svelte'
  import { livePod } from './runpod-rental'
  import PodChoice from './PodChoice.svelte'
  import ToolkitAccess from './ToolkitAccess.svelte'
  import TrainingFiles from './TrainingFiles.svelte'

  let {
    note,
    asked,
  }: {
    note: Msg
    /** the reply that asked for them, where the chat shows it */
    asked?: Msg
  } = $props()

  const rental = $derived(runpod.rental)
  const pod = $derived(rental?.open ? livePod(rental) : undefined)
  /** the pod it tells of is over, as far as the page knows */
  const gone = $derived(
    !!note.toolkit && !!rental && pod?.toolkit?.password !== note.toolkit.password,
  )

  const trained = $derived(
    runpod.trainings.find((training) => training.id === note.training)?.name ?? 'the training',
  )

  function goTo() {
    if (note.about && note.step !== undefined) void goToStep(note.about, note.step)
  }
</script>

<div class="note is-{note.state}" id="msg-{note.id}" role="note">
  <p class="note__line">
    <Icon name={note.state === 'ok' ? 'check' : note.what === 'cap' ? 'info' : 'x'} size="sm" />
    <span>{note.said}</span>
    {#if asked}
      <button class="note__go" onclick={goTo}><Icon name="up" size="xs" />Go to it</button>
    {/if}
  </p>
  {#if note.left}<p>{note.left}</p>{/if}
  {#if note.why}<p class="note__why">{note.why}</p>{/if}
  {#if note.toolkit}
    {#if gone}
      <p>That pod is over.</p>
    {:else}
      <ToolkitAccess address={note.toolkit.address} password={note.toolkit.password} />
    {/if}
  {/if}
  {#if note.what === 'cap' && rental?.open && rental.id === note.rental}<RaiseCap {rental} />{/if}
  {#if note.what === 'stuck' && rental?.stuck && rental.id === note.rental}<PodChoice {rental} />{/if}
  {#if note.training}<TrainingFiles id={note.training} name={trained} only={note.checkpoint} />{/if}
</div>

<style>
  .note {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 2px 0 2px 12px;
    border-left: 2px solid var(--accent);
    font-size: 13px;
    color: var(--ink-muted);
  }
  .note.is-err {
    border-left-color: var(--del);
  }
  .note.is-stopped {
    border-left-color: var(--line);
  }
  .note p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .note__line {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .note__go {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 3px;
    padding: 0;
    border: none;
    background: none;
    color: var(--accent-text);
    font: inherit;
    cursor: pointer;
  }
  .note__go:hover {
    text-decoration: underline;
  }
  .note.is-err .note__why {
    color: var(--del);
  }
</style>
