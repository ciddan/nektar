<script lang="ts">
  // The open conversation's title in the top bar. A click lets it be renamed: Enter saves the
  // new title, and Escape or a click elsewhere keeps the old one.
  import { renameConversation } from './convs.svelte'

  let { title }: { title: string } = $props()

  let editing = $state(false)
  let draft = $state('')

  function edit() {
    draft = title
    editing = true
  }

  function save(event: SubmitEvent) {
    event.preventDefault()
    renameConversation(draft)
    editing = false
  }

  /** Puts the cursor in the field, with the title selected. */
  function selectAll(input: HTMLInputElement) {
    input.focus()
    input.select()
  }
</script>

{#if editing}
  <form class="rename" onsubmit={save}>
    <input
      class="input"
      aria-label="Conversation title"
      bind:value={draft}
      use:selectAll
      onblur={() => (editing = false)}
      onkeydown={(event) => {
        if (event.key !== 'Escape') return
        event.preventDefault() // it doesn't stop a reply too
        editing = false
      }}
    />
  </form>
{:else}
  <button class="top__title title-button" title="Rename the conversation" onclick={edit}>
    {title}
  </button>
{/if}

<style>
  .rename {
    min-width: 0;
    flex: 0 1 360px;
  }
  .title-button {
    border: 0;
    background: transparent;
    padding: 0;
    text-align: left;
    cursor: text;
  }
</style>
