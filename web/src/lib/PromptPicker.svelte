<script lang="ts">
  import { store } from './convs.svelte'
  import Icon from './Icon.svelte'
  import PromptMenu from './PromptMenu.svelte'
  import { findPrompt, promptName } from './prompts.svelte'

  let { top = false }: { top?: boolean } = $props()
  let open = $state(false)
  let root: HTMLDivElement
  let trigger: HTMLButtonElement
  const menuId = $props.id()

  const id = $derived(store.cur?.promptId ?? null)
  const selected = $derived(findPrompt(id))
  const label = $derived(selected ? promptName(selected) : id ? 'Prompt deleted' : 'No system prompt')

  function close() {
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
      close()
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
  <PromptMenu {open} {top} id={menuId} onclose={close} />
</div>

<style>
  .prompt-picker__label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .prompt-picker--top :global(.menu) {
    width: 340px;
  }
</style>
