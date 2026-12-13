<script lang="ts" module>
  /** What a picture is, under it, and what can be done with it. */
  export interface PictureDetail {
    /** its name, who made it and when */
    caption: string
    /** shows its message in the chat */
    go: () => void
    /** saves it as it was kept; none for a picture kept only scaled */
    save?: () => void
  }
</script>

<script lang="ts">
  // A message's pictures, one at a time, as large as the window allows. Escape, the close
  // button or a click beside the picture closes it; the arrow keys and buttons go through the
  // message's other pictures. Opened from the files rail, it says what each picture is and can go
  // to its message or save it.
  import Icon from './Icon.svelte'
  import { storedImage } from './stored-image'

  let {
    images,
    index = $bindable(),
    details,
    onclose,
  }: { images: string[]; index: number; details?: PictureDetail[]; onclose: () => void } = $props()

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
>
  <img use:storedImage={images[index]} alt="Attached, {index + 1} of {images.length}" />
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
        <button class="lightbox__go" onclick={detail.go}><Icon name="cont" size="sm" />Go to message</button>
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
  .lightbox::backdrop {
    background: rgba(0, 0, 0, 0.86);
  }
  img {
    max-width: calc(100vw - 128px);
    max-height: calc(100vh - 96px);
    object-fit: contain;
    border-radius: 8px;
    box-shadow: var(--sh-pop);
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
