<script module lang="ts">
  import { chat, compactNow } from './chat.svelte'
  import { canCompact, COMPACT_AT, contextSize, tokensUsed } from './context.svelte'
  import type { Conv } from './convs.svelte'
  import { findPrompt } from './prompts.svelte'
  import { settings } from './settings.svelte'

  /** How much of the model's context a conversation fills, and whether summarizing its earlier
   * messages could free some up. Also the phone's settings button and sheet show it. */
  export function contextUse(conv: Conv) {
    const size = contextSize(settings.model)
    const used = tokensUsed(conv.messages, conv.messages.length, findPrompt(conv.promptId)?.text ?? '')
    const share = size ? Math.min(1, used / size) : 0
    return {
      size,
      used,
      share,
      full: share > COMPACT_AT,
      possible: !chat.busy && canCompact(conv.messages),
    }
  }
</script>

<script lang="ts">
  // How much of the model's context the open conversation fills. A click summarizes its earlier
  // messages, to free the context up.
  import { fmt, nf } from './util'

  let { conv }: { conv: Conv } = $props()

  const use = $derived(contextUse(conv))

  /** 950, 18.2k, 131k */
  const short = (n: number) => (n < 1000 ? String(n) : fmt(n / 1000, n < 100_000 ? 1 : 0) + 'k')

  const title = $derived(
    `About ${nf(use.used)} of the model's ${nf(use.size ?? 0)} tokens of context are in use.` +
      (use.possible ? ' Click to summarize the earlier messages and free it up.' : ''),
  )
</script>

{#if use.size}
  <button
    class="meter"
    class:full={use.full}
    aria-label="Context in use: {title}"
    aria-disabled={!use.possible}
    {title}
    onclick={() => use.possible && compactNow()}
  >
    <span class="meter__bar"><i style:width="{use.share * 100}%"></i></span>
    <span>{short(use.used)} / {short(use.size)}</span>
  </button>
{/if}

<style>
  .meter {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 30px;
    padding: 0 9px;
    border: 1px solid transparent;
    border-radius: 8px;
    background: none;
    color: var(--ink-muted);
    font: inherit;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    cursor: pointer;
  }
  .meter:hover:not([aria-disabled='true']) {
    border-color: var(--line);
    color: var(--ink-soft);
  }
  .meter[aria-disabled='true'] {
    cursor: default;
  }
  .meter__bar {
    width: 34px;
    height: 5px;
    border-radius: 3px;
    background: var(--line);
    overflow: hidden;
  }
  .meter__bar i {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--ink-muted);
  }
  .full {
    color: var(--warn-text);
  }
  .full .meter__bar i {
    background: var(--warn-text);
  }
  @container (max-width: 570px) {
    .meter {
      display: none;
    }
  }
</style>
