<script lang="ts">
  // What the model thought in one round of its work, as a line that opens to the thought. The one
  // being written is open when the user keeps the model's thinking open (Reasoning.svelte), until
  // they open or close it themselves.
  import Icon from './Icon.svelte'
  import { renderMarkdown } from './markdown'
  import { opens } from './opens'
  import { settings } from './settings.svelte'
  import { nf } from './util'

  let { text, live }: { text: string; /** being written now */ live: boolean } = $props()

  /** opened or closed by the user; until then, open while written if they keep thinking open */
  let chosen = $state<boolean | null>(null)
  const open = $derived(chosen ?? (live && settings.thinkOpenLive))

  function ontoggle(e: Event) {
    const isOpen = (e.currentTarget as HTMLDetailsElement).open
    if (isOpen !== open) chosen = isOpen
  }
</script>

<details class="thought" {@attach opens(() => open)} {ontoggle}>
  <summary>
    <Icon name="bulb" size="xs" />
    <span>{live ? 'Thinking' : 'Thought'}</span>
    <small>{nf(text.length)} characters</small>
    <Icon name="chev" size="xs" />
  </summary>
  {#if open}
    <div class="thought__body">{@html renderMarkdown(text)}</div>
  {/if}
</details>

<style>
  .thought {
    min-width: 0;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  .thought > summary {
    list-style: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
    user-select: none;
    -webkit-user-select: none;
  }
  .thought > summary::-webkit-details-marker {
    display: none;
  }
  .thought > summary:hover {
    color: var(--ink);
  }
  .thought small {
    font-size: 11.5px;
    opacity: 0.85;
    font-variant-numeric: tabular-nums;
  }
  /* the chevron points right while the thought is closed, and turns down as it opens */
  .thought > summary > :global(.ic:last-child) {
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .thought[open] > summary > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .thought > summary > :global(.ic:last-child) {
      transition: none;
    }
  }
  .thought__body {
    margin: 6px 0 2px 6px;
    padding: 0 0 0 12px;
    border-left: 2px solid var(--line);
    line-height: 1.6;
    overflow-wrap: anywhere;
  }
  /* the HTML markdown.ts writes */
  .thought__body :global(p) {
    margin: 0 0 8px;
  }
  .thought__body :global(ul) {
    margin: 0;
    padding-left: 22px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
</style>
