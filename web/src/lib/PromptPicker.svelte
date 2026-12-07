<script lang="ts">
  import { choosePrompt, store } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { mascotAct } from './mascot/mascot'
  import { findPrompt, promptName, promptPreview, prompts } from './prompts.svelte'

  let { top = false }: { top?: boolean } = $props()
  let open = $state(false)
  let root: HTMLDivElement
  let trigger: HTMLButtonElement
  const menuId = $props.id()

  const id = $derived(store.cur?.promptId ?? null)
  const selected = $derived(findPrompt(id))
  const label = $derived(selected ? promptName(selected) : id ? 'Prompt deleted' : 'No system prompt')

  function pick(value: string | null) {
    if (value !== id) mascotAct('flap')
    choosePrompt(value)
    open = false
    trigger.focus()
  }
</script>

<svelte:window
  onclickcapture={(e) => {
    if (e.target instanceof Node && !root.contains(e.target)) open = false
  }}
  onkeydowncapture={(e) => {
    // before the page's own Escape, which would stop a reply
    if (open && e.key === 'Escape') {
      e.preventDefault()
      open = false
      trigger.focus()
    }
  }}
/>

<div class="picker prompt-picker" class:prompt-picker--top={top} bind:this={root}>
  <button
    class={top ? 'chip' : 'picker__btn'}
    aria-label={'System prompt: ' + label}
    aria-expanded={open}
    aria-controls={menuId}
    title={label}
    bind:this={trigger}
    onclick={() => (open = !open)}
  >
    <Icon name="list" size={top ? 'sm' : ''} /><span class="prompt-picker__label">{label}</span><Icon name="chev" size="sm" />
  </button>
  <div class="menu" class:menu--top={top} class:open id={menuId}>
    <button class="menu__item" aria-pressed={!selected} onclick={() => pick(null)}>
      <span class="menu__icon"><Icon name="x" size="sm" /></span>
      <span class="menu__text"><b>None</b></span>
      {#if !selected}<Icon name="check" size="sm" />{/if}
    </button>
    {#each prompts.items as prompt (prompt.id)}
      <button class="menu__item" aria-pressed={prompt.id === id} onclick={() => pick(prompt.id)}>
        <span class="menu__icon"><Icon name="list" size="sm" /></span>
        <span class="menu__text"><b>{promptName(prompt)}</b><small>{promptPreview(prompt)}</small></span>
        {#if prompt.id === id}<Icon name="check" size="sm" />{/if}
      </button>
    {/each}
    <div class="menu__foot">
      <a href="#prompts" onclick={() => (open = false)}>Manage prompts…</a>
    </div>
  </div>
</div>

<style>
  .prompt-picker :is(.menu__text b, .menu__text small, .prompt-picker__label) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .prompt-picker--top .menu {
    width: 340px;
  }
</style>
