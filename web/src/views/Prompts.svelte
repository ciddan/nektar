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

<div class="page__body library-page">
  <div class="wrap">
    {#if prompts.items.length}
      <div class="library">
        <section class="card library-list" aria-label="System prompts">
          <div class="library-list__tools">
            <label class="navsearch">
              <Icon name="search" size="sm" />
              <input type="search" aria-label="Search prompts" placeholder="Search prompts" bind:value={query} />
            </label>
            <button class="sbtn sbtn--primary" onclick={() => add()}><Icon name="plus" size="sm" />New prompt</button>
          </div>
          {#each filtered as p (p.id)}
            {@const name = promptName(p)}
            <div class="library-row" class:current={p.id === selectedId}>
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
              <button class="btn-icon library-row__delete" aria-label={'Delete ' + name} title="Delete" onclick={() => askDelete(p)}>
                <Icon name="x" size="sm" />
              </button>
            </div>
          {:else}
            <p class="sub library-list__empty">No matching prompts.</p>
          {/each}
        </section>

        {#if selected}
          {@const p = selected}
          <section class="card form library-editor" aria-label="Prompt editor">
            <label class="field">
              <span>Name</span>
              <input class="input" placeholder="Untitled prompt" value={p.name} bind:this={nameInput} oninput={(e) => editPrompt(p, 'name', e.currentTarget.value)} />
            </label>
            <label class="field">
              <span>System prompt</span>
              <textarea class="area" rows="12" placeholder="Give the model instructions for this chat…" value={p.text} oninput={(e) => editPrompt(p, 'text', e.currentTarget.value)}></textarea>
            </label>
            <p class="sub library-editor__count" title="Estimated at four characters per token">~{nf(tokens)} tokens</p>
          </section>
        {/if}
      </div>
    {:else}
      <section class="card library-empty">
        <span class="menu__icon"><Icon name="list" /></span>
        <h1 class="h2">System prompts</h1>
        <p class="sub">A system prompt gives the model instructions for a chat. Save prompts here and choose one beside the model picker.</p>
        <button class="sbtn sbtn--primary" onclick={() => add()}><Icon name="plus" size="sm" />New prompt</button>
      </section>
    {/if}
  </div>
</div>

<dialog class="card library-delete" aria-labelledby="library-delete-title" bind:this={deleteDialog}>
  <h2 class="h2" id="library-delete-title">Delete {pending ? promptName(pending) : 'prompt'}?</h2>
  <p class="sub">Chats that use this prompt will continue without a system prompt.</p>
  <div class="row">
    <form method="dialog"><button class="sbtn">Cancel</button></form>
    <button class="sbtn library-row__delete" onclick={remove}>Delete prompt</button>
  </div>
</dialog>
