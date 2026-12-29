<script lang="ts">
  // The bin, opened from the foot of the chat list: the chats deleted from the list, latest
  // first, each to restore or to delete for good, and the whole bin to empty. Emptying asks
  // once, as nothing comes back from it; the rest happens at once.
  import { bin, deleteForGood, emptyBin, loadBin, restore } from './bin.svelte'
  import { goesIn } from './bin-time'
  import Dialog from './Dialog.svelte'
  import Icon from './Icon.svelte'
  import { pathName } from './projects.svelte'
  import { settings } from './settings.svelte'

  let dialog = $state<Dialog>()
  /** Empty bin was pressed: it asks before anything goes */
  let emptying = $state(false)
  /** when it was opened, for how long each chat has left */
  let now = $state(Date.now())

  const count = $derived(bin.chats.length === 1 ? '1 chat' : `${bin.chats.length} chats`)
  const days = $derived(settings.binDays === 1 ? '1 day' : `${settings.binDays} days`)

  export function open() {
    emptying = false
    now = Date.now()
    dialog?.open()
    void loadBin()
  }

  function empty() {
    emptyBin()
    emptying = false
  }
</script>

<Dialog
  bind:this={dialog}
  kind="bin"
  width={480}
  tallest={640}
  stacked
  described
  onclose={() => (emptying = false)}
>
  {#snippet children(ids)}
  <div class="bin__head">
    <span class="bin__icon"><Icon name="trash" /></span>
    <div>
      <h2 class="h2" id={ids.title}>Bin</h2>
      <p class="sub" id={ids.about}>
        Deleted chats wait here {days}, then go for good with the files only they use. The number
        of days is in Settings, under General.
      </p>
    </div>
    <button class="btn-icon" aria-label="Close the bin" onclick={() => dialog?.close()}
      ><Icon name="x" /></button
    >
  </div>
  {#if bin.chats.length}
    <ul class="bin__list" aria-label="Chats in the bin">
      {#each bin.chats as c (c.id)}
        <li>
          <div class="bin__what">
            <span class="bin__title" title={c.title}>{c.title}</span>
            <small>
              {#if pathName(c)}From {pathName(c)} ·{/if}
              Goes for good {goesIn(c.binned, settings.binDays, now)}
            </small>
          </div>
          <button class="sbtn" aria-label="Restore {c.title}" onclick={() => restore(c)}>Restore</button>
          <button
            class="btn-icon bin__delete"
            title="Delete for good"
            aria-label="Delete {c.title} for good"
            onclick={() => deleteForGood(c.id)}><Icon name="trash" size="sm" /></button
          >
        </li>
      {/each}
    </ul>
  {:else}
    <p class="bin__empty">The bin is empty.</p>
  {/if}
  {/snippet}
  {#snippet actions()}
    {#if emptying}
      <span class="bin__ask" role="alert">Delete {count} for good? This can’t be undone.</span>
      <button class="sbtn" onclick={() => (emptying = false)}>Cancel</button>
      <button class="sbtn sbtn--danger-solid" onclick={empty}>Delete for good</button>
    {:else}
      <button class="sbtn" disabled={!bin.chats.length} onclick={() => (emptying = true)}>
        Empty bin…
      </button>
      <button class="sbtn" onclick={() => dialog?.close()}>Done</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .bin__head {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  .bin__head > div {
    flex: 1;
  }
  .bin__head .sub {
    margin-bottom: 0;
  }
  .bin__icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: var(--surface-2);
    color: var(--ink-soft);
  }
  .bin__list {
    min-height: 0;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface-2);
  }
  .bin__list li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 8px 8px 12px;
  }
  .bin__list li + li {
    border-top: 1px solid var(--line-soft);
  }
  .bin__what {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }
  .bin__title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13.5px;
  }
  .bin__what small {
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .bin__list .sbtn {
    height: 30px;
    padding: 0 10px;
    font-size: 12.5px;
  }
  .bin__delete {
    width: 30px;
    height: 30px;
    color: var(--ink-muted);
  }
  .bin__delete:hover {
    color: var(--del);
  }
  .bin__empty {
    margin: 0;
    padding: 18px 12px;
    border: 1px dashed var(--line);
    border-radius: 12px;
    color: var(--ink-muted);
    text-align: center;
    font-size: 13px;
  }
  .bin__ask {
    flex: 1;
    min-width: 12em;
    color: var(--ink-soft);
    font-size: 13px;
  }
</style>
