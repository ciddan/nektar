<script lang="ts" module>
  /** What a picture is, under it, and what can be done with it. */
  export interface PictureDetail {
    /** its name, who made it and when */
    caption: string
    /** shows its message in the chat; none where the picture is shown from its message */
    go?: () => void
    /** saves it as it was kept; none for a picture kept only scaled */
    save?: () => void
    /** where it came from on the web, each opened in the browser: its page, the picture itself */
    links?: { label: string; href: string }[]
  }
</script>

<script lang="ts">
  // A message's pictures, one at a time, as large as the window allows. Escape, the close
  // button or a click beside the picture closes it; the arrow keys and buttons go through the
  // message's other pictures, and on a touch screen a swipe. Opened from the files rail, it says what each picture is and can go
  // to its message or save it.
  import Icon from './Icon.svelte'
  import { attachmentPath } from './store-api'
  import { showStored } from './stored-image'

  let {
    images,
    index = $bindable(),
    details,
    pathOf = attachmentPath,
    onclose,
  }: {
    images: string[]
    index: number
    details?: PictureDetail[]
    /** where each of `images` is: stored pictures by their hash, unless it says otherwise */
    pathOf?: (image: string) => string
    onclose: () => void
  } = $props()

  const picture = (node: HTMLImageElement, image: string | undefined) =>
    showStored(node, image, pathOf)

  const detail = $derived(details?.[index])

  let dialog: HTMLDialogElement
  const many = $derived(images.length > 1)

  $effect(() => {
    dialog.showModal()
    return () => dialog.close()
  })

  const step = (by: number) => (index = (index + by + images.length) % images.length)

  // Escape is handled here rather than by the dialog, and marked as handled, so the page's own
  // Escape doesn't also stop a reply
  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') onclose()
    else if (many && e.key === 'ArrowLeft') step(-1)
    else if (many && e.key === 'ArrowRight') step(1)
    else return
    e.preventDefault()
  }

  // a click on the dialog itself, not on what it holds, is a click beside the picture
  function onclick(e: MouseEvent) {
    if (e.target === e.currentTarget) onclose()
  }

  // ---- a swipe: a finger across the picture, which follows it, goes to the next one or the
  // one before. A mouse is left to its clicks.

  /** how far across a finger goes for a swipe, in pixels */
  const SWIPE = 50
  /** where the finger came down, while it is down */
  let start = $state<{ x: number; y: number } | null>(null)
  /** how far it has gone across: the picture moves with it */
  let across = $state(0)
  /** a swipe just went: the click its lifting makes does nothing */
  let swiped = false

  function onpointerdown(e: PointerEvent) {
    if (!many || e.pointerType !== 'touch' || !e.isPrimary) return
    start = { x: e.clientX, y: e.clientY }
  }

  function onpointermove(e: PointerEvent) {
    if (start) across = e.clientX - start.x
  }

  function onpointerup(e: PointerEvent) {
    if (!start) return
    const dx = e.clientX - start.x
    const dy = e.clientY - start.y
    start = null
    across = 0
    if (Math.abs(dx) < SWIPE || Math.abs(dx) < Math.abs(dy)) return
    swiped = true
    step(dx < 0 ? 1 : -1)
  }

  function onpointercancel() {
    start = null
    across = 0
  }

  function onclickcapture(e: MouseEvent) {
    if (!swiped) return
    swiped = false
    e.stopPropagation()
  }
</script>

<!-- the keys are handled above; the click closes it from beside the picture -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class="lightbox"
  aria-label="Picture {index + 1} of {images.length}"
  bind:this={dialog}
  onclose={onclose}
  {onkeydown}
  {onclick}
  {onclickcapture}
  {onpointerdown}
  {onpointermove}
  {onpointerup}
  {onpointercancel}
>
  <img
    use:picture={images[index]}
    alt="Attached, {index + 1} of {images.length}"
    class:following={start !== null}
    style:translate="{across}px 0"
  />
  <button class="lightbox__btn lightbox__close" title="Close" onclick={onclose}><Icon name="x" /></button>
  {#if many}
    <button class="lightbox__btn lightbox__prev" title="Previous picture" onclick={() => step(-1)}
      ><Icon name="chev" /></button
    >
    <button class="lightbox__btn lightbox__next" title="Next picture" onclick={() => step(1)}
      ><Icon name="chev" /></button
    >
  {/if}
  {#if detail}
    <div class="lightbox__about">
      {#if many}<span class="lightbox__at">{index + 1} / {images.length}</span>{/if}
      <span class="lightbox__caption">{detail.caption}</span>
      <span class="lightbox__actions">
        {#each detail.links ?? [] as link (link.href)}
          <a class="lightbox__go" href={link.href} target="_blank" rel="noopener noreferrer"
            ><Icon name="link" size="sm" />{link.label}</a
          >
        {/each}
        {#if detail.go}
          <button class="lightbox__go" onclick={detail.go}><Icon name="cont" size="sm" />Go to message</button>
        {/if}
        {#if detail.save}
          <button class="lightbox__btn lightbox__save" title="Save the picture" onclick={detail.save}
            ><Icon name="download" size="sm" /></button
          >
        {/if}
      </span>
    </div>
  {:else if many}
    <span class="lightbox__count">{index + 1} / {images.length}</span>
  {/if}
</dialog>

<style>
  .lightbox {
    width: 100vw;
    height: 100vh;
    max-width: none;
    max-height: none;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    display: grid;
    place-items: center;
    outline: none;
  }
  /* a finger across it is the page's, for a swipe; up and down and pinching stay the browser's */
  .lightbox {
    touch-action: pan-y pinch-zoom;
  }
  .lightbox::backdrop {
    background: rgba(0, 0, 0, 0.86);
  }
  img {
    max-width: calc(100vw - 128px);
    max-height: calc(100vh - 96px);
    object-fit: contain;
    border-radius: 8px;
    box-shadow: var(--sh-pop);
    transition: translate var(--dur);
  }
  img.following {
    transition: none;
  }
  .lightbox__btn {
    position: fixed;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border: 0;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.12);
    color: #fff;
    cursor: pointer;
  }
  .lightbox__btn:hover,
  .lightbox__btn:focus-visible {
    background: rgba(255, 255, 255, 0.24);
  }
  .lightbox__close {
    top: 16px;
    right: 16px;
  }
  .lightbox__prev,
  .lightbox__next {
    top: 50%;
    translate: 0 -50%;
  }
  .lightbox__prev {
    left: 16px;
    rotate: 90deg;
  }
  .lightbox__next {
    right: 16px;
    rotate: -90deg;
  }
  .lightbox__count {
    position: fixed;
    bottom: 18px;
    left: 50%;
    translate: -50% 0;
    color: rgba(255, 255, 255, 0.8);
    font-size: 13px;
  }
  /* what the picture is, and going to its message: along the foot */
  .lightbox__about {
    position: fixed;
    bottom: 16px;
    left: 50%;
    translate: -50% 0;
    display: flex;
    align-items: center;
    gap: 14px;
    max-width: calc(100vw - 32px);
    padding: 7px 7px 7px 16px;
    border-radius: 14px;
    background: rgba(20, 22, 28, 0.82);
    color: rgba(255, 255, 255, 0.8);
    font-size: 13px;
    white-space: nowrap;
  }
  .lightbox__at {
    padding-right: 14px;
    border-right: 1px solid rgba(255, 255, 255, 0.2);
    font-variant-numeric: tabular-nums;
  }
  .lightbox__caption {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .lightbox__actions {
    display: flex;
    gap: 6px;
    flex: none;
  }
  .lightbox__go {
    text-decoration: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 34px;
    padding: 0 12px;
    border: 0;
    border-radius: 9px;
    background: #fff;
    color: #111318;
    font: inherit;
    font-weight: 600;
    cursor: pointer;
  }
  .lightbox__go:hover,
  .lightbox__go:focus-visible {
    background: #e4e7ed;
  }
  .lightbox__save {
    position: static;
    width: 34px;
    height: 34px;
    border-radius: 9px;
  }
  /* a phone: the line takes the width, its buttons a thumb's size */
  @media (max-width: 700px) {
    img {
      max-width: calc(100vw - 24px);
      max-height: calc(100vh - 190px);
    }
    .lightbox__about {
      left: 12px;
      right: 12px;
      translate: none;
      flex-wrap: wrap;
      gap: 10px;
      padding: 12px;
      white-space: normal;
    }
    .lightbox__actions {
      width: 100%;
    }
    .lightbox__go {
      flex: 1;
      justify-content: center;
      height: 44px;
    }
    .lightbox__save {
      width: 44px;
      height: 44px;
    }
  }
</style>
