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
