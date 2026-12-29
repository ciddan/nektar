<script lang="ts">
  // A message as Markdown, finished or still streaming. The text is split at its top-level code
  // blocks; Svelte then updates only the segment that changed, so the prose above a code block is
  // not redrawn and a code block keeps its scroll position while it grows.
  import CodeBlock from './CodeBlock.svelte'
  import { segments, type Source } from './markdown'

  let {
    text,
    sources = null,
    streaming = false,
    label,
  }: {
    text: string
    sources?: Source[] | null
    streaming?: boolean
    /** what it is, for a screen reader, where that isn't plain from what holds it */
    label?: string
  } = $props()

  const parts = $derived(segments(text, sources))
</script>

<div class="md" role={label ? 'group' : undefined} aria-label={label}>
  {#each parts as segment, i (i)}
    {#if segment.kind === 'code'}
      <CodeBlock code={segment.text} lang={segment.lang} />
    {:else}
      <div class="mdseg">{@html segment.html}</div>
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
  /* A box of its own, not display: contents: WebKit takes a wrapper without a box for the
     paragraph, so a triple-click selected every paragraph after the one clicked. */
  .mdseg {
    display: flex;
    flex-direction: column;
    gap: inherit;
    min-width: 0;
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
