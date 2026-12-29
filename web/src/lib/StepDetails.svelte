<script lang="ts">
  // A step of a reply that opens: a line that says what was done and how it went, and under it,
  // once opened, what there is to see of it. Red when it failed. WorkPanel.svelte takes the
  // frame off those it lists.
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import type { StepState } from './server-types'

  interface Props {
    /** the class that names the kind of step */
    kind: 'run' | 'install' | 'img'
    state: StepState
    icon: string
    /** what was done */
    said: Snippet
    /** dots after it: the step goes on */
    going: boolean
    /** the rest of the line. A `small` says how it ended, red when it failed; one of the class
     * `also` adds to it. */
    rest?: Snippet
    children: Snippet
    /** what holds code goes nearer the frame, as the code has one of its own */
    code?: boolean
    /** what shows under the line also while it is closed */
    below?: Snippet
    /** the element's id, to go to it (reveal.ts) */
    id?: string
  }

  let { kind, state, icon, said, going, rest, children, code = false, below, id }: Props = $props()
</script>

{#snippet inside()}
  <summary class="folds">
    <Icon name={icon} size="sm" />
    <span>{@render said()}</span>
    {#if going}<span class="dots"><i></i><i></i><i></i></span>{/if}
    {@render rest?.()}
    <Icon name="chev" size="sm" />
  </summary>
  <div class="body" class:code>{@render children()}</div>
{/snippet}

{#if below}
  <div class="step {kind} is-{state}" {id}>
    <details>{@render inside()}</details>
    {@render below()}
  </div>
{:else}
  <details class="step {kind} is-{state}" {id}>{@render inside()}</details>
{/if}

<style>
  .step {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .step.is-err {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line));
  }
  summary {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 13px;
    font-size: 13px;
    color: var(--ink-muted);
  }
  summary:hover {
    color: var(--ink);
  }
  summary > :global(.ic:last-child) {
    margin-left: auto;
  }
  summary :global(b) {
    color: var(--ink-soft);
    font-weight: 600;
  }
  summary > :global(small) {
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .step.is-err summary > :global(small:not(.also)) {
    color: var(--del);
    font-weight: 600;
  }
  summary > :global(.also)::before {
    content: '· ';
  }
  .body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 13px 12px;
  }
  .body.code {
    padding: 0 10px 10px;
  }
  /* why it failed, what else is to be said, and what the program printed as it failed */
  .body > :global(.why) {
    margin: 0;
    font-size: 13px;
    color: var(--del);
  }
  .body > :global(.quiet) {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  .body > :global(.errors .codeblock) {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line-soft));
  }
</style>
