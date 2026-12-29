<script module lang="ts">
  import type { Snippet } from 'svelte'

  /** The ids of what names and describes a dialog, for one that draws its own heading. */
  export interface DialogIds {
    title: string
    about: string
  }

  export interface DialogProps {
    /** its heading, which names it; none when what it holds has one, of the id it is given */
    title?: string
    /** something in it has the id `about`, and describes it */
    described?: boolean
    /** how wide it is in px, less where the window is narrower */
    width: number
    /** no wider than what it holds needs */
    snug?: boolean
    /** how tall it may be in px: what it holds has to scroll */
    tallest?: number
    /** what it holds is stacked with room between */
    stacked?: boolean
    /** it is doing what it was asked to: Escape doesn't close it, and its own buttons mustn't */
    busy?: boolean
    onclose?: () => void
    /** Escape, unless it is busy: closes it, but for what this prevents */
    oncancel?: (event: Event) => void
    /** a class that names it, for tests */
    kind?: string
  }
</script>

<script lang="ts">
  // A dialog over the page: a card that is as wide as there is room for, named by its heading, with
  // its buttons at the lower right. Whoever has it opens and closes it. One that asks before
  // something is done is ConfirmDialog.svelte, and a picture shown large is Lightbox.svelte.
  interface Props extends DialogProps {
    children: Snippet<[DialogIds]>
    /** its buttons, where they aren't part of a form in it */
    actions?: Snippet
  }

  let {
    title,
    described = false,
    width,
    snug = false,
    tallest,
    stacked = false,
    busy = false,
    onclose,
    oncancel,
    kind = '',
    children,
    actions,
  }: Props = $props()

  const id = $props.id()
  const ids: DialogIds = { title: `${id}-title`, about: `${id}-about` }

  let dialog: HTMLDialogElement

  export const open = () => dialog.showModal()
  export const close = () => dialog.close()
  export const isOpen = () => dialog.open
</script>

<dialog
  class="card {kind}"
  class:snug
  class:stacked
  class:capped={tallest !== undefined}
  style:--width="{width}px"
  style:--tallest={tallest === undefined ? undefined : `${tallest}px`}
  aria-labelledby={ids.title}
  aria-describedby={described ? ids.about : undefined}
  bind:this={dialog}
  oncancel={(e) => {
    if (busy) e.preventDefault()
    else oncancel?.(e)
  }}
  {onclose}
>
  {#if title}<h2 class="h2" id={ids.title}>{title}</h2>{/if}
  {@render children(ids)}
  {#if actions}<div class="row row--end">{@render actions()}</div>{/if}
</dialog>

<style>
  dialog {
    width: min(var(--width), calc(100vw - 32px));
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .snug {
    width: fit-content;
    max-width: min(var(--width), calc(100vw - 32px));
  }
  .capped {
    max-height: min(var(--tallest), calc(100dvh - 32px));
  }
  .stacked[open] {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  dialog::backdrop {
    background: #0008;
  }
</style>
