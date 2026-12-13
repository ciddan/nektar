<script lang="ts">
  // Where files deleted on the Files page were in a message: a quiet tile for a picture, a
  // struck-out chip for another file, its name on hover. `small` in a picture note.
  import type { DeletedFile } from './convs.svelte'
  import Icon from './Icon.svelte'

  let { deleted, small = false }: { deleted: DeletedFile[]; small?: boolean } = $props()

  const pictures = $derived(deleted.filter((file) => file.picture))
  const others = $derived(deleted.filter((file) => !file.picture))
</script>

<div class="deleted-files">
  {#if pictures.length}
    <div class="deleted-files__pictures">
      {#each pictures as file, k (k)}
        <span class="deleted-picture" class:small title={file.name ? `${file.name} was deleted` : 'The picture was deleted'}
          ><Icon name="image" size="sm" />{small ? 'Deleted' : 'Picture deleted'}</span
        >
      {/each}
    </div>
  {/if}
  {#if others.length}
    <div class="deleted-files__chips">
      {#each others as file, k (k)}
        <span class="deleted-chip" title="{file.name ?? 'The file'} was deleted"
          ><Icon name="file" size="xs" /><s>{file.name ?? 'File'}</s><small>deleted</small></span
        >
      {/each}
    </div>
  {/if}
</div>

<style>
  .deleted-files {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .deleted-files__pictures,
  .deleted-files__chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .deleted-picture {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 128px;
    height: 104px;
    border: 1px dashed var(--line);
    border-radius: 10px;
    color: var(--ink-muted);
    font-size: 12px;
  }
  .deleted-picture.small {
    width: 64px;
    height: 64px;
    border-radius: 8px;
    font-size: 11px;
  }
  .deleted-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 4px 9px;
    border: 1px dashed var(--line);
    border-radius: 8px;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  .deleted-chip s {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .deleted-chip small {
    flex: none;
    font-size: 11px;
  }
</style>
