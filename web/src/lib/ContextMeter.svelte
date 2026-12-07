<script lang="ts">
  // How much of the model's context the open conversation fills. A click summarizes its earlier
  // messages, to free the context up.
  import { chat, compactNow } from './chat.svelte'
  import { canCompact, COMPACT_AT, contextSize, tokensUsed } from './context.svelte'
  import type { Conv } from './convs.svelte'
  import { findPrompt } from './prompts.svelte'
  import { settings } from './settings.svelte'
  import { fmt, nf } from './util'

  let { conv }: { conv: Conv } = $props()

  const size = $derived(contextSize(settings.model))
  const used = $derived(tokensUsed(conv.messages, conv.messages.length, findPrompt(conv.promptId)?.text ?? ''))
  const share = $derived(size ? Math.min(1, used / size) : 0)
  const possible = $derived(!chat.busy && canCompact(conv.messages))

  /** 950, 18.2k, 131k */
  const short = (n: number) => (n < 1000 ? String(n) : fmt(n / 1000, n < 100_000 ? 1 : 0) + 'k')

  const title = $derived(
    `About ${nf(used)} of the model's ${nf(size ?? 0)} tokens of context are in use.` +
      (possible ? ' Click to summarize the earlier messages and free it up.' : ''),
  )
</script>

{#if size}
  <button
    class="meter"
    class:full={share > COMPACT_AT}
    aria-label="Context in use: {title}"
    aria-disabled={!possible}
    {title}
    onclick={() => possible && compactNow()}
  >
    <span class="meter__bar"><i style:width="{share * 100}%"></i></span>
    <span>{short(used)} / {short(size)}</span>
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
