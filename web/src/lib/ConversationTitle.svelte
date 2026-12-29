<script lang="ts">
  // The open conversation's title in the top bar. A click lets it be renamed: Enter saves the
  // new title, and Escape or a click elsewhere keeps the old one.
  import { renameConversation } from './convs.svelte'
  import InlineEdit from './InlineEdit.svelte'

  let { title }: { title: string } = $props()

  let editing = $state(false)
</script>

{#if editing}
  <div class="rename">
    <InlineEdit
      look="page"
      label="Conversation title"
      value={title}
      blur="cancel"
      onsave={(name) => {
        editing = false
        renameConversation(name)
      }}
      oncancel={() => (editing = false)}
    />
  </div>
{:else}
  <button class="top__title title-button" title="Rename the conversation" onclick={() => (editing = true)}>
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
