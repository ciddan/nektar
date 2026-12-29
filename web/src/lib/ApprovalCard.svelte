<script lang="ts">
  // The card of something the model asked for that waits for the user, under the reply that asked:
  // what it is and where it stands, what there is to see before they say yes, their buttons, and
  // why the last of them didn't work. Its frame has the accent's colour while it waits. What is
  // asked, and what the buttons do, is each kind's own (ProposalCard, MemoryCard, TrainingCard).
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'

  interface Props {
    /** a class that names the kind of card, for tests */
    kind: string
    /** what the card is about, for who can't see its place */
    label: string
    icon: string
    /** what is asked, in a <span> */
    head: Snippet
    /** the head says only what is asked, in a quieter colour: of what is under it */
    caption?: boolean
    waiting: boolean
    /** where it stands: "Waiting for you", "Approved"; nothing when that isn't known */
    stands: string
    children: Snippet
    /** the user's buttons, while they have a say */
    actions?: Snippet | false
    /** why the last one didn't work */
    problem?: string | null
    /** more room between its parts, for those that are boxes themselves */
    roomy?: boolean
  }

  let {
    kind,
    label,
    icon,
    head,
    caption = false,
    waiting,
    stands,
    children,
    actions,
    problem,
    roomy = false,
  }: Props = $props()
</script>

<article class="approval {kind}" class:waiting class:roomy aria-label={label}>
  <div class="head" class:caption>
    <Icon name={icon} size="sm" />
    {@render head()}
    {#if stands}<span class="badge" class:badge--plain={!waiting}>{stands}</span>{/if}
  </div>
  {@render children()}
  {#if actions}<div class="row actions">{@render actions()}</div>{/if}
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
</article>

<style>
  .approval {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 13px;
  }
  .approval.waiting {
    border-color: var(--accent);
  }
  .approval.roomy {
    gap: 10px;
  }
  .approval > :global(p) {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .head.caption {
    color: var(--ink-muted);
  }
  .head > :global(span:first-of-type) {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .head .badge {
    margin-left: auto;
    flex: none;
  }
  .actions {
    gap: 6px;
  }
  .problem {
    color: var(--warn-text);
  }
</style>
