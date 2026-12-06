<script lang="ts">
  // A web page from a reply, beside the chat. It runs in a sandboxed frame with scripts but no
  // origin of its own: it can't reach this page, its storage or the server's API.
  import Icon from './Icon.svelte'
  import { closePreview, preview } from './preview.svelte'

  let content: HTMLDivElement | undefined = $state()

  const lines = $derived(preview.html.split('\n'))

  function fullscreen() {
    content?.requestFullscreen?.()
  }
</script>

<aside class="artifact-panel" aria-label="Page preview">
  <div class="artifact-panel__head" role="tablist">
    <button
      class="ptab"
      role="tab"
      aria-selected={preview.tab === 'page'}
      onclick={() => (preview.tab = 'page')}><Icon name="link" size="sm" />{preview.name}</button
    >
    <button
      class="ptab"
      role="tab"
      aria-selected={preview.tab === 'code'}
      onclick={() => (preview.tab = 'code')}>Code</button
    >
    <span class="spacer"></span>
    <button class="btn-icon" title="Run the page again" onclick={() => preview.runs++}>
      <Icon name="retry" />
    </button>
    <button class="btn-icon" title="Full screen" onclick={fullscreen}><Icon name="expand" /></button>
    <button class="btn-icon" title="Close the panel" onclick={closePreview}>
      <Icon name="panel-r" />
    </button>
  </div>
  <div class="artifact-content" bind:this={content}>
    {#if preview.open}
      {#key preview.runs}
        <iframe
          title={preview.name}
          sandbox="allow-scripts"
          referrerpolicy="no-referrer"
          srcdoc={preview.html}
          hidden={preview.tab !== 'page'}
        ></iframe>
      {/key}
    {/if}
    {#if preview.tab === 'code'}
      <pre class="artifact-code">{#each lines as line, i (i)}<span class="ln">{i + 1}</span
          >{line}{'\n'}{/each}</pre>
    {/if}
  </div>
</aside>

<style>
  .artifact-panel {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border-left: 1px solid var(--line);
    overflow: hidden;
  }
  :global(.app:not([data-preview='open'])) .artifact-panel {
    border-left: 0;
  }
  .artifact-panel__head {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 60px;
    flex: none;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
    min-width: 420px;
  }
  .ptab {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 13px;
    border: 0;
    border-radius: 11px;
    background: transparent;
    color: var(--ink-muted);
    font-size: 13px;
    font-weight: 500;
    cursor: pointer;
  }
  .ptab[aria-selected='true'] {
    background: var(--surface-2);
    color: var(--ink);
    font-weight: 600;
  }
  .artifact-content {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    min-width: 420px;
  }
  .artifact-content iframe {
    flex: 1;
    width: 100%;
    border: 0;
    background: #0f1a24;
  }
  .artifact-code {
    flex: 1;
    min-height: 0;
    overflow: auto;
    margin: 0;
    padding: 16px 18px;
    background: var(--code-bg);
    color: #e3e7ea;
    font: 400 12.5px/1.65 var(--mono);
    white-space: pre;
  }
  .ln {
    display: inline-block;
    width: 34px;
    color: #5d6770;
    user-select: none;
  }
</style>
