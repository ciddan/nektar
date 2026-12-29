<script lang="ts">
  // A note from Nektar in the chat, not a message of the user's: news of LoRAs being trained. That
  // the pod is up, with how to connect to it; that a training is at a checkpoint, or
  // over, with what it made;
  // that the pod is about to reach its cap, with a button to raise it; that it is stopped with files
  // on it, with what can be done; or that it is over.
  import type { Msg } from './convs.svelte'
  import RaiseCap from './RaiseCap.svelte'
  import { runpod } from './runpod.svelte'
  import { livePod } from './runpod-rental'
  import PodChoice from './PodChoice.svelte'
  import ThreadNote from './ThreadNote.svelte'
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
</script>

<ThreadNote
  {note}
  {asked}
  icon={note.state === 'ok' ? 'check' : note.what === 'cap' ? 'info' : 'x'}
  said={note.said}
  left={note.left}
  why={note.why}
>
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
</ThreadNote>
