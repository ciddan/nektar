<script lang="ts">
  // A step of a reply that is a line: an icon, what was done, and at the end how it went. What is
  // the same for every step is said here: that it goes on, why it failed, that the user stopped
  // it. Its verb in each state comes from stepVerb (turn-work.ts).
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import type { StepState } from './server-types'
  import { stepGoes } from './turn-work'

  interface Props {
    state: StepState
    /** the icon, unless `lead` stands in its place */
    icon?: string
    lead?: Snippet
    /** what was done, cut short when there isn't room for it all */
    children: Snippet
    /** how it went, once it is done */
    how?: string
    /** why it failed */
    err?: string
    /** the reason has lines of its own to keep */
    lines?: boolean
    /** what stands after all that */
    end?: Snippet
    /** a class that names the kind of line, for its own styles and for tests */
    kind?: string
    title?: string
  }

  let {
    state,
    icon,
    lead,
    children,
    how = '',
    err = '',
    lines = false,
    end,
    kind = '',
    title,
  }: Props = $props()

  const goes = $derived(stepGoes({ state }))
</script>

<div class="wstep is-{state} {kind}" {title}>
  {#if lead}{@render lead()}{:else if icon}<Icon name={icon} size="sm" />{/if}
  <span>{@render children()}</span>
  <small class:lines>
    {#if goes === 'going'}<span class="dots"><i></i><i></i><i></i></span>
    {:else if goes === 'err'}{err}
    {:else if goes === 'stopped'}stopped by you
    {:else}{how}{/if}
  </small>
  {@render end?.()}
</div>

<style>
  .wstep {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--ink-muted);
    min-width: 0;
  }
  .wstep span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .wstep :global(b) {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .wstep small {
    margin-left: auto;
    flex: none;
    font-size: 11.5px;
  }
  /* a failed step keeps its query, and says why on the line below, as long as it takes */
  .wstep.is-err {
    flex-wrap: wrap;
    row-gap: 2px;
  }
  /* beside its icon, however narrow: the reason takes the next line */
  .wstep.is-err span {
    flex: 1 1 0;
  }
  .wstep.is-err small {
    flex: 1 1 100%;
    margin-left: 24px; /* under the query, past the icon and the gap */
    color: var(--del);
  }
  .wstep.is-err small.lines {
    white-space: pre-line;
  }
</style>
