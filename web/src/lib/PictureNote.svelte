<script lang="ts">
  // A note from Nektar in the chat, not a message of the user's: pictures it made in the
  // background are done, or couldn't be made. It names when they were asked for, links up to the
  // reply that asked, and shows them small. Nektar's look at them, when there is one, follows as a
  // reply.
  import type { Msg } from './convs.svelte'
  import DeletedFiles from './DeletedFiles.svelte'
  import Icon from './Icon.svelte'
  import { openStep } from './reveal'
  import { storedImage } from './stored-image'
  import { scrollToMessage } from './thread-window.svelte'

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

  function goTo() {
    const about = note.about
    if (!about) return
    void scrollToMessage(about, () => (note.step === undefined ? null : openStep(about, note.step)))
  }
</script>

<div class="note is-{note.state}" id="msg-{note.id}" role="note">
  <p class="note__line">
    <Icon name={note.state === 'ok' ? 'image' : 'x'} size="sm" />
    <span>{said}{when ? ` · asked for at ${when}` : ''}</span>
    {#if asked}
      <button class="note__go" onclick={goTo}><Icon name="up" size="xs" />Go to it</button>
    {/if}
  </p>
  {#if why}<p class="note__why">{why}</p>{/if}
  {#if images.length}
    <div class="note__pictures">
      {#each images as hash, k (hash)}
        <button title="Show the picture larger" onclick={() => onenlarge(images, k)}
          ><img use:storedImage={hash} alt="Made in the background" /></button
        >
      {/each}
    </div>
  {/if}
  {#if note.deleted?.length}
    <DeletedFiles deleted={note.deleted} small />
  {/if}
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
  .note__line {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
  }
  .note__go {
    display: inline-flex;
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
  .note__why {
    margin: 0;
    color: var(--del);
  }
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
