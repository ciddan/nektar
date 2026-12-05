<script lang="ts">
  import { tick } from 'svelte'
  import { store } from '../lib/convs.svelte'
  import Icon from '../lib/Icon.svelte'
  import {
    createPrompt,
    deletePrompt,
    editPrompt,
    findPrompt,
    promptName,
    promptPreview,
    prompts,
    type Prompt,
  } from '../lib/prompts.svelte'
  import { nf } from '../lib/util'

  let selectedId = $state(findPrompt(store.cur?.promptId)?.id ?? prompts.items[0]?.id)
  let query = $state('')
  let pending = $state<Prompt | null>(null)
  let nameInput = $state<HTMLInputElement>()
  let deleteDialog: HTMLDialogElement

  const selected = $derived(findPrompt(selectedId))
  const filtered = $derived.by(() => {
    const needle = query.trim().toLowerCase()
    return prompts.items.filter(
      (p) => promptName(p).toLowerCase().includes(needle) || p.text.toLowerCase().includes(needle),
    )
  })
  const tokens = $derived(Math.ceil((selected?.text.trim().length ?? 0) / 4))

  async function add(copy?: Prompt) {
    selectedId = createPrompt(copy)
    query = ''
    await tick()
    nameInput?.focus()
    nameInput?.select()
  }

  function askDelete(p: Prompt) {
    pending = p
    deleteDialog.showModal()
  }

  function remove() {
    if (!pending) return
    deletePrompt(pending.id)
    if (selectedId === pending.id) selectedId = prompts.items[0]?.id
    deleteDialog.close()
  }
</script>

<div class="page__body">
  <div class="wrap">
    {#if !prompts.saved}
      <p class="notice" role="status">Changes could not be saved to browser storage.</p>
    {/if}
    {#if prompts.items.length}
      <div class="prompt-library">
        <section class="card prompt-list" aria-label="System prompts">
          <div class="prompt-list__tools">
            <label class="navsearch">
              <Icon name="search" size="sm" />
              <input type="search" aria-label="Search prompts" placeholder="Search prompts" bind:value={query} />
            </label>
            <button class="sbtn sbtn--primary" onclick={() => add()}><Icon name="plus" size="sm" />New prompt</button>
          </div>
          {#each filtered as p (p.id)}
            {@const name = promptName(p)}
            <div class="prompt-row" class:current={p.id === selectedId}>
              <button class="menu__item" aria-pressed={p.id === selectedId} onclick={() => (selectedId = p.id)}>
                <span class="menu__icon"><Icon name="list" size="sm" /></span>
                <span class="menu__text">
                  <b title={name}>{name}</b>
                  <small title={promptPreview(p)}>{promptPreview(p)}</small>
                </span>
              </button>
              <button class="btn-icon" aria-label={'Duplicate ' + name} title="Duplicate" onclick={() => add(p)}>
                <Icon name="copy" size="sm" />
              </button>
              <button class="btn-icon prompt-row__delete" aria-label={'Delete ' + name} title="Delete" onclick={() => askDelete(p)}>
                <Icon name="x" size="sm" />
              </button>
            </div>
          {:else}
            <p class="sub prompt-list__empty">No matching prompts.</p>
          {/each}
        </section>

        {#if selected}
          {@const p = selected}
          <section class="card form prompt-editor" aria-label="Prompt editor">
            <label class="field">
              <span>Name</span>
              <input class="input" placeholder="Untitled prompt" value={p.name} bind:this={nameInput} oninput={(e) => editPrompt(p, 'name', e.currentTarget.value)} />
            </label>
            <label class="field">
              <span>System prompt</span>
              <textarea class="area" rows="12" placeholder="Give the model instructions for this chat…" value={p.text} oninput={(e) => editPrompt(p, 'text', e.currentTarget.value)}></textarea>
            </label>
            <p class="sub prompt-editor__count" title="Estimated at four characters per token">~{nf(tokens)} tokens</p>
          </section>
        {/if}
      </div>
    {:else}
      <section class="card prompt-empty">
        <span class="menu__icon"><Icon name="list" /></span>
        <h1 class="h2">System prompts</h1>
        <p class="sub">A system prompt gives the model instructions for a chat. Save prompts here and choose one beside the model picker.</p>
        <button class="sbtn sbtn--primary" onclick={() => add()}><Icon name="plus" size="sm" />New prompt</button>
      </section>
    {/if}
  </div>
</div>

<dialog class="card prompt-delete" aria-labelledby="prompt-delete-title" bind:this={deleteDialog}>
  <h2 class="h2" id="prompt-delete-title">Delete {pending ? promptName(pending) : 'prompt'}?</h2>
  <p class="sub">Chats that use this prompt will continue without a system prompt.</p>
  <div class="row">
    <form method="dialog"><button class="sbtn">Cancel</button></form>
    <button class="sbtn prompt-row__delete" onclick={remove}>Delete prompt</button>
  </div>
</dialog>

<style>
  .page__body {
    container-type: inline-size;
  }
  .prompt-library {
    display: grid;
    grid-template-columns: minmax(280px, 2fr) minmax(0, 3fr);
    gap: 16px;
    align-items: start;
  }
  .prompt-list {
    padding: 8px;
  }
  .prompt-list__tools {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px;
    align-items: center;
  }
  .prompt-list__tools .navsearch {
    flex: 1 1 150px;
    margin: 0;
  }
  .prompt-list__tools .sbtn {
    height: 38px;
  }
  .prompt-row {
    display: flex;
    align-items: center;
    gap: 2px;
    padding-right: 6px;
    border: 1px solid transparent;
    border-radius: 12px;
  }
  .prompt-row.current {
    background: var(--surface-2);
    border-color: var(--line);
  }
  .prompt-row.current .menu__icon {
    background: var(--accent-tint);
    color: var(--accent-text);
  }
  .prompt-row .menu__item {
    min-width: 0;
  }
  .prompt-row .btn-icon {
    flex: none;
    width: 30px;
    height: 30px;
  }
  .prompt-row__delete:hover {
    color: var(--del);
  }
  .menu__text :is(b, small) {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .prompt-list__empty {
    margin: 12px;
  }
  .prompt-editor textarea {
    min-height: 220px;
  }
  .prompt-editor__count {
    margin: 0;
    text-align: right;
  }
  .prompt-empty {
    display: grid;
    justify-items: center;
    text-align: center;
    gap: 12px;
    padding: 56px 24px;
  }
  .prompt-empty p {
    max-width: 44ch;
    margin: 0 0 4px;
  }
  .prompt-delete {
    color: var(--ink);
    max-width: min(440px, calc(100vw - 32px));
    overflow-wrap: anywhere;
  }
  .prompt-delete::backdrop {
    background: #0008;
  }
  .prompt-delete .row {
    justify-content: flex-end;
  }
  @container (max-width: 730px) {
    .prompt-library {
      grid-template-columns: 1fr;
    }
  }
</style>
