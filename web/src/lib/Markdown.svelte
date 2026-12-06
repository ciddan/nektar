<script lang="ts">
  // An answer as Markdown, finished or still streaming. The text is split at its code blocks;
  // Svelte then updates only the segment that changed, so the prose above a code block is not
  // redrawn and a code block keeps its scroll position while it grows.
  import CodeBlock from './CodeBlock.svelte'
  import { mdBlock, splitFences, type Source } from './markdown'

  let {
    text,
    sources = null,
    streaming = false,
  }: { text: string; sources?: Source[] | null; streaming?: boolean } = $props()

  const segments = $derived(splitFences(text))
</script>

<div class="md">
  {#each segments as segment, i (i)}
    {#if segment.kind === 'code'}
      <CodeBlock code={segment.text} lang={segment.lang} />
    {:else}
      <div class="mdseg">{@html mdBlock(segment.text, sources)}</div>
    {/if}
  {/each}
  {#if streaming && text}<span class="caret"></span>{/if}
</div>

<style>
  .md {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    max-width: 100%;
    line-height: 1.65;
  }
  /* the HTML markdown.ts writes for the text between code blocks */
  .md :global(p) {
    margin: 0;
  }
  .md :global(ul),
  .md :global(ol) {
    margin: 0;
    padding-left: 22px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .md :global(p),
  .md :global(li) {
    overflow-wrap: anywhere;
  }
  .md :global(a) {
    color: var(--accent-text);
    overflow-wrap: anywhere;
    word-break: break-all;
  }
  .mdseg {
    display: contents;
  }
  /* the end of a reply that is still coming */
  .caret {
    display: inline-block;
    width: 8px;
    height: 16px;
    margin-left: 2px;
    vertical-align: -2px;
    background: var(--accent);
    animation: blink 0.8s infinite;
  }
  @keyframes blink {
    50% {
      opacity: 0.2;
    }
  }
</style>
