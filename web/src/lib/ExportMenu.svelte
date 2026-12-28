<script lang="ts">
  // The top bar's export menu: the open conversation as a file, Markdown to read or JSON to keep,
  // with its pictures.
  import type { Conv } from './convs.svelte'
  import { dismissable } from './dismissable'
  import { exportConversation } from './export'
  import Icon from './Icon.svelte'

  let { conv }: { conv: Conv } = $props()

  let open = $state(false)
  let error = $state('')

  /** A click anywhere else, or Escape, closes the menu, and takes the last error with it. */
  function close() {
    open = false
    error = ''
  }

  /** Has the server write the file, which may fail. */
  async function save(write: () => Promise<void>) {
    try {
      await write()
    } catch {
      error = 'Couldn’t export the conversation.'
    }
  }
</script>

<span class="popwrap">
  <button
    class="btn-icon"
    title="Export the conversation"
    use:dismissable={{ open, close }}
    onclick={() => (open = !open)}
  >
    <Icon name="download" />
  </button>
  <div class="pop" class:open>
    <button onclick={() => save(() => exportConversation(conv, 'markdown'))}>
      <Icon name="file" size="sm" />Markdown (.md)
    </button>
    <button onclick={() => save(() => exportConversation(conv, 'json'))}>
      <Icon name="file" size="sm" />JSON (.json)
    </button>
  </div>
  {#if error}<p class="notice export-error" role="alert">{error}</p>{/if}
</span>

<style>
  .export-error {
    position: absolute;
    z-index: 30;
    top: calc(100% + 8px);
    right: 0;
    width: max-content;
  }
</style>
