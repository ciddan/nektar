<script lang="ts">
  // The open chat's files, in a column beside it (files-rail.svelte.ts says when).
  import ChatFiles from './ChatFiles.svelte'
  import { openChatFileCount, toggleFilesRail } from './files-rail.svelte'
  import Icon from './Icon.svelte'
</script>

<aside class="files-rail" aria-label="Files in this chat">
  <div class="files-rail__head">
    <h2>Files</h2>
    <span class="files-rail__count">{openChatFileCount()}</span>
    <span class="files-rail__spacer"></span>
    <button class="btn-icon" title="Close the files" onclick={toggleFilesRail}><Icon name="panel-r" /></button>
  </div>
  <div class="files-rail__list">
    <ChatFiles />
  </div>
</aside>

<style>
  .files-rail {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border-left: 1px solid var(--line);
    overflow: hidden;
  }
  /* the rail keeps its width while its column slides open, rather than reflow */
  .files-rail__head,
  .files-rail__list {
    min-width: var(--files-w);
    box-sizing: border-box;
  }
  .files-rail__head {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 60px;
    flex: none;
    padding: 0 12px 0 18px;
  }
  .files-rail__head h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 700;
  }
  .files-rail__count {
    color: var(--ink-muted);
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }
  .files-rail__spacer {
    flex: 1;
  }
  .files-rail__list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 0 12px 16px;
  }
</style>
