<script lang="ts">
  // A note from Nektar in the chat, not a message of the user's: pictures it made in the
  // background are done, or couldn't be made. It names when they were asked for, links up to the
  // reply that asked, and shows them small. Nektar's look at them, when there is one, follows as a
  // reply.
  import type { Msg } from './convs.svelte'
  import DeletedFiles from './DeletedFiles.svelte'
  import { storedPreview } from './stored-image'
  import ThreadNote from './ThreadNote.svelte'

  let {
    note,
    asked,
    onenlarge,
  }: {
    note: Msg
    /** the reply that asked for the pictures, where the chat shows it */
    asked?: Msg
    onenlarge: (images: string[], index: number) => void
  } = $props()

  const images = $derived(note.images ?? [])
  const step = $derived(note.step === undefined ? undefined : asked?.steps?.[note.step])
  const what = $derived(images.length > 1 ? `${images.length} pictures` : 'picture')
  const said = $derived(
    note.state === 'ok'
      ? `The ${what} ${images.length > 1 ? 'are' : 'is'} done`
      : note.state === 'stopped'
        ? 'You stopped the picture'
        : "The picture couldn't be made",
  )
  /** when the pictures were asked for, as a time of day */
  const when = $derived.by(() => {
    const started = step?.kind === 'image' ? step.started : undefined
    if (!started) return ''
    return new Date(started).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  })
  const why = $derived(note.state === 'err' && step?.kind === 'image' ? step.err : undefined)
</script>

<ThreadNote
  {note}
  {asked}
  icon={note.state === 'ok' ? 'image' : 'x'}
  said="{said}{when ? ` · asked for at ${when}` : ''}"
  {why}
>
  {#if images.length}
    <div class="note__pictures">
      {#each images as hash, k (k)}
        <button title="Show the picture larger" onclick={() => onenlarge(images, k)}
          ><img use:storedPreview={hash} alt="Made in the background" /></button
        >
      {/each}
    </div>
  {/if}
  {#if note.deleted?.length}
    <DeletedFiles deleted={note.deleted} small />
  {/if}
</ThreadNote>

<style>
  .note__pictures {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .note__pictures button {
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: none;
    overflow: hidden;
    cursor: zoom-in;
  }
  .note__pictures img {
    display: block;
    width: 96px;
    height: 64px;
    object-fit: cover;
  }
</style>
