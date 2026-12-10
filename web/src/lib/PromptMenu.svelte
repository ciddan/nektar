<script lang="ts">
  // The system prompts, to pick one for the open conversation. Shown under PromptPicker.svelte's
  // button, and in the chat's settings sheet on a phone (ChatSheet.svelte).
  import { choosePrompt, store } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { mascotAct } from './mascot/mascot'
  import { findPrompt, promptName, promptPreview, prompts } from './prompts.svelte'

  let {
    open = true,
    top = false,
    sheet = false,
    id: menuId,
    onclose,
  }: {
    open?: boolean
    top?: boolean
    sheet?: boolean
    id?: string
    /** after a pick, or the link to the Prompts page */
    onclose: () => void
  } = $props()

  const id = $derived(store.cur?.promptId ?? null)
  const selected = $derived(findPrompt(id))

  function pick(value: string | null) {
    if (value !== id) mascotAct('flap')
    choosePrompt(value)
    onclose()
  }
</script>

<div class="menu prompt-menu" class:menu--top={top} class:menu--sheet={sheet} class:open id={menuId}>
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
    <a href="#prompts" onclick={onclose}>Manage prompts…</a>
  </div>
</div>

<style>
  .prompt-menu :is(.menu__text b, .menu__text small) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
