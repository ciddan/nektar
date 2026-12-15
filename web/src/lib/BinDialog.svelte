<script lang="ts">
  // The bin, opened from the foot of the chat list: the chats deleted from the list, latest
  // first, each to restore or to delete for good, and the whole bin to empty. Emptying asks
  // once, as nothing comes back from it; the rest happens at once.
  import { bin, deleteForGood, emptyBin, loadBin, restore } from './bin.svelte'
  import { goesIn } from './bin-time'
  import Icon from './Icon.svelte'
  import { pathName } from './projects.svelte'
  import { settings } from './settings.svelte'

  let dialog = $state<HTMLDialogElement>()
  /** Empty bin was pressed: it asks before anything goes */
  let emptying = $state(false)
  /** when it was opened, for how long each chat has left */
  let now = $state(Date.now())

  const count = $derived(bin.chats.length === 1 ? '1 chat' : `${bin.chats.length} chats`)
  const days = $derived(settings.binDays === 1 ? '1 day' : `${settings.binDays} days`)

  export function open() {
    emptying = false
    now = Date.now()
    dialog?.showModal()
    void loadBin()
  }

  function empty() {
    emptyBin()
    emptying = false
  }
</script>

<dialog
  class="card bin"
  aria-labelledby="bin-title"
  aria-describedby="bin-what"
  bind:this={dialog}
  onclose={() => (emptying = false)}
>
  <div class="bin__head">
    <span class="bin__icon"><Icon name="trash" /></span>
    <div>
      <h2 class="h2" id="bin-title">Bin</h2>
      <p class="sub" id="bin-what">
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
  <div class="row bin__foot">
    {#if emptying}
      <span class="bin__ask" role="alert">Delete {count} for good? This can’t be undone.</span>
      <button class="sbtn" onclick={() => (emptying = false)}>Cancel</button>
      <button class="sbtn bin__go" onclick={empty}>Delete for good</button>
    {:else}
      <button class="sbtn" disabled={!bin.chats.length} onclick={() => (emptying = true)}>
        Empty bin…
      </button>
      <button class="sbtn" onclick={() => dialog?.close()}>Done</button>
    {/if}
  </div>
</dialog>

<style>
  .bin {
    width: min(480px, calc(100vw - 32px));
    max-height: min(640px, calc(100dvh - 32px));
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .bin[open] {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .bin::backdrop {
    background: #0008;
  }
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
  .bin__foot {
    justify-content: flex-end;
    flex-wrap: wrap;
  }
  .bin__ask {
    flex: 1;
    min-width: 12em;
    color: var(--ink-soft);
    font-size: 13px;
  }
  /* the one button here that can't be taken back */
  .bin__go {
    background: var(--del);
    border-color: var(--del);
    color: var(--bg);
  }
  .bin__go:hover {
    background: color-mix(in srgb, var(--del) 88%, var(--ink));
    color: var(--bg);
  }
</style>
