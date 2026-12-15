<script lang="ts">
  // The model's proposals, each a card (ProposalCard.svelte): those a reply made, under it, or
  // those that wait for the user, on the Documents page. Above two or more that wait, one line
  // approves or rejects them all. Edit, then approve opens one in the Documents view, whose Save
  // approves it as edited.
  import {
    approveProposal,
    documentsView,
    proposals,
    readProposal,
    rejectProposal,
    type ProposalView,
  } from '../doc-store.svelte'
  import { go } from '../router.svelte'
  import ProposalCard from './ProposalCard.svelte'

  let { ids }: { ids: string[] } = $props()

  /** each proposal as read, by its id */
  let views = $state<Record<string, ProposalView>>({})
  /** those an approval or rejection is on its way for */
  let busy = $state<Record<string, boolean>>({})
  /** why the last action on each failed */
  let problems = $state<Record<string, string | null>>({})
  /** why the proposals couldn't be read */
  let failed = $state<string | null>(null)

  const reason = (error: unknown) => (error instanceof Error ? error.message : String(error))

  // each proposal read once, as its id comes: a reply's arrive as it is written
  $effect(() => {
    for (const id of ids) {
      if (views[id]) continue
      readProposal(id)
        .then((view) => (views[id] = view))
        .catch((error: unknown) => (failed = `Couldn’t read a proposal. ${reason(error)}`.trim()))
    }
  })

  /** A proposal as it is now: as read, with what was done to it since on this page. */
  function current(id: string): ProposalView | null {
    const view = views[id]
    if (!view) return null
    const done = proposals.settled[id]
    return done ? { ...view, ...done } : view
  }

  const shown = $derived(ids.map(current).filter((v): v is ProposalView => v !== null))
  const waiting = $derived(shown.filter((v) => v.state === 'pending'))

  /** Reads a proposal again: the document it changes may have changed since. */
  async function reread(id: string) {
    try {
      views[id] = await readProposal(id)
    } catch {
      // the card shows it as it was
    }
  }

  async function approve(id: string) {
    busy[id] = true
    problems[id] = null
    try {
      await approveProposal(id)
    } catch (error) {
      problems[id] = `Couldn’t approve it. ${reason(error)}`.trim()
      await reread(id)
    }
    busy[id] = false
  }

  async function reject(id: string) {
    busy[id] = true
    problems[id] = null
    try {
      await rejectProposal(id)
    } catch (error) {
      problems[id] = `Couldn’t reject it. ${reason(error)}`.trim()
      await reread(id)
    }
    busy[id] = false
  }

  function edit(view: ProposalView) {
    documentsView.edit = view
    go('documents')
  }

  /** Does `action` to each proposal that waits, one at a time. */
  async function each(action: (id: string) => Promise<void>) {
    for (const view of waiting) await action(view.id)
  }
</script>

{#if shown.length}
  <div class="proposals">
    {#if waiting.length > 1}
      <div class="proposals__all">
        <span>{waiting.length} proposals wait for you</span>
        <button class="sbtn" onclick={() => each(approve)}>Approve all</button>
        <button class="sbtn" onclick={() => each(reject)}>Reject all</button>
      </div>
    {/if}
    {#each shown as view (view.id)}
      <ProposalCard
        {view}
        busy={busy[view.id] ?? false}
        problem={problems[view.id] ?? null}
        onapprove={() => approve(view.id)}
        onedit={() => edit(view)}
        onreject={() => reject(view.id)}
      />
    {/each}
  </div>
{/if}
{#if failed}<p class="problem" role="alert">{failed}</p>{/if}

<style>
  .proposals {
    display: grid;
    gap: 8px;
    margin: 8px 0;
  }
  .proposals__all {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .proposals__all span {
    margin-right: auto;
  }
</style>
