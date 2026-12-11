<script lang="ts">
  // The attachments waiting above the message box, each with a button that takes it off.
  import { docLabel, remove } from './attachments.svelte'
  import { composer } from './drafts.svelte'
  import Icon from './Icon.svelte'
  import { storedPreview } from './stored-image'

  const short = (name: string, max: number) => (name.length > max ? name.slice(0, max - 1) + '…' : name)
  const attachments = $derived(composer.draft)
</script>

{#if attachments.docs.length || attachments.images.length || attachments.readingImages}
  <div class="composer-chips">
    {#each attachments.docs as d (d.id)}
      <span class="cchip" title={d.note || d.name}>
        <Icon name="file" size="sm" />{short(d.name, 36)}<small class="dlab">{docLabel(d)}</small>
        <button title="Remove the document" onclick={() => remove(d.id)}><Icon name="x" size="xs" /></button>
      </span>
    {/each}
    {#each attachments.images as image (image.id)}
      <span class="cchip" title={image.name}>
        <img class="thumb" use:storedPreview={image.hash} alt="" />{short(image.name, 28)}
        <button title="Remove the image" onclick={() => remove(image.id)}><Icon name="x" size="xs" /></button>
      </span>
    {/each}
    {#if attachments.readingImages}
      <span class="cchip"><Icon name="image" size="sm" /><small class="dlab">reading...</small></span>
    {/if}
  </div>
{/if}

<style>
  .composer-chips {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    max-width: 930px;
    margin: 0 auto 8px;
  }
  .cchip {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 34px;
    padding: 0 6px 0 10px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--surface);
    font-size: 13px;
    color: var(--ink-soft);
  }
  .thumb {
    width: 22px;
    height: 22px;
    border-radius: 5px;
    object-fit: cover;
    background: linear-gradient(135deg, var(--accent), var(--violet));
  }
  .dlab {
    color: var(--ink-muted);
    font-size: 11.5px;
    margin-left: 2px;
  }
  .cchip button {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink-muted);
    cursor: pointer;
  }
</style>
