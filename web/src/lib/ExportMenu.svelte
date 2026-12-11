<script lang="ts">
  // The top bar's export menu: the open conversation as a file, Markdown to read or JSON to keep,
  // with its pictures.
  import { clickElsewhere } from './click-elsewhere'
  import type { Conv } from './convs.svelte'
  import { exportJson, exportMarkdown } from './export'
  import Icon from './Icon.svelte'
  import { settings } from './settings.svelte'

  let { conv }: { conv: Conv } = $props()

  let open = $state(false)
  let error = $state('')

  /** A click anywhere else closes the menu, and takes the last error with it. */
  function close() {
    open = false
    error = ''
  }

  /** Writes the file; its pictures come from the server, which may fail. */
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
    use:clickElsewhere={close}
    onclick={() => (open = !open)}
  >
    <Icon name="download" />
  </button>
  <div class="pop" class:open>
    <button onclick={() => save(() => exportMarkdown(conv))}>
      <Icon name="file" size="sm" />Markdown (.md)
    </button>
    <button onclick={() => save(() => exportJson(conv, settings.model))}>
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
