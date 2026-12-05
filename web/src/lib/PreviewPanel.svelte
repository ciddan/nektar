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
    <span class="top__spacer"></span>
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
