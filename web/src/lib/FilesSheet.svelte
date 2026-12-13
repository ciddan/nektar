<script lang="ts">
  // The open chat's files on a phone, in a sheet from the top bar's button. Going to a message
  // closes it.
  import ChatFiles from './ChatFiles.svelte'
  import { openChatFileCount } from './files-rail.svelte'
  import Sheet from './Sheet.svelte'

  let { onclose }: { onclose: () => void } = $props()
</script>

<Sheet label="Files in this chat" {onclose}>
  <div class="files-sheet">
    <h2>Files <span>{openChatFileCount()}</span></h2>
    <ChatFiles onleave={onclose} />
  </div>
</Sheet>

<style>
  .files-sheet {
    padding: 0 4px;
  }
  h2 {
    margin: 2px 4px 12px;
    font-size: 16px;
    font-weight: 700;
  }
  h2 span {
    margin-left: 4px;
    color: var(--ink-muted);
    font-size: 13px;
    font-weight: 500;
  }
</style>
