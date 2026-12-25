<script lang="ts">
  // The pictures an image search found, under the reply's work as a map is: a grid of their
  // thumbnails, which the server fetched and keeps with the chat, so the page asks no other site
  // for them. A click shows one larger, with links to the page it's on and to the picture itself,
  // which open in the browser.
  import type { ImageSearchStep } from './convs.svelte'
  import Lightbox, { type PictureDetail } from './Lightbox.svelte'
  import { storedThumbnail } from './stored-image'
  import { host, nf, webUrl } from './util'

  let { step }: { step: ImageSearchStep } = $props()

  /** the picture shown larger, by its place in the grid */
  let shown = $state<number | null>(null)
  let index = $state(0)

  const thumbs = $derived(step.pictures.map((p) => p.thumb))

  /** What the larger view says of each picture, and its links out. */
  const details = $derived<PictureDetail[]>(
    step.pictures.map((p) => ({
      caption: [p.title || 'Untitled', p.size && `${nf(p.size[0])}×${nf(p.size[1])}`, host(p.page)]
        .filter(Boolean)
        .join(' · '),
      links: [
        { label: 'Its page', href: webUrl(p.page) },
        { label: 'The picture', href: webUrl(p.image) },
      ],
    })),
  )

  function open(at: number) {
    index = at
    shown = at
  }
</script>

{#if step.state === 'ok' && step.pictures.length}
  <figure class="found" aria-label="Pictures found for {step.q}{step.page ? `, page ${step.page}` : ''}">
    <figcaption>
      {nf(step.pictures.length)}
      {step.pictures.length === 1 ? 'picture' : 'pictures'} for <b>{step.q}</b>{#if step.page}, page {step.page}{/if}
    </figcaption>
    <ul>
      {#each step.pictures as picture, i (picture.thumb)}
        <li>
          <button title={picture.title || host(picture.page)} onclick={() => open(i)}>
            <img use:storedThumbnail={picture.thumb} alt={picture.title || 'A picture found'} loading="lazy" />
          </button>
        </li>
      {/each}
    </ul>
  </figure>
{/if}

{#if shown !== null}
  <Lightbox images={thumbs} bind:index {details} onclose={() => (shown = null)} />
{/if}

<style>
  .found {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 10px 0;
  }
  figcaption {
    color: var(--ink-muted);
    font-size: 12.5px;
  }
  figcaption b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  /* as many across as fit, three to six in a reply's column, two or three on a phone */
  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(104px, 1fr));
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  button {
    display: block;
    width: 100%;
    aspect-ratio: 1;
    padding: 0;
    border: 1px solid var(--line-soft);
    border-radius: 8px;
    overflow: hidden;
    background: var(--surface-2);
    cursor: zoom-in;
  }
  button:hover,
  button:focus-visible {
    border-color: var(--accent);
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
