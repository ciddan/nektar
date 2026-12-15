<script lang="ts">
  // A change the model proposed to a document, or a new one: what it changes, why, and where it
  // stands. While it waits, the user approves it, edits it first, or rejects it; nothing changes
  // until they approve it. ProposalCards.svelte lists them and does what the buttons ask.
  import { type DocumentFile, type ProposalView } from '../doc-store.svelte'
  import Icon from '../Icon.svelte'
  import { changes, shortText } from '../json-doc'

  let {
    view,
    busy,
    problem,
    onapprove,
    onedit,
    onreject,
  }: {
    view: ProposalView
    /** an approval or rejection is on its way */
    busy: boolean
    /** why the last one failed */
    problem: string | null
    onapprove: () => void
    onedit: () => void
    onreject: () => void
  } = $props()

  /** A file of `all` by its name, case aside, as the store names them. */
  const named = (all: DocumentFile[], name: string) =>
    all.find((f) => f.name.toLowerCase() === name.toLowerCase())

  /** how many changes are listed before "Show all" */
  const LISTED = 8

  const isNew = $derived(view.document_id === null)
  const pending = $derived(view.state === 'pending')
  const list = $derived(changes(view.before?.document ?? {}, view.document))
  let showAll = $state(false)
  const shown = $derived(showAll ? list : list.slice(0, LISTED))

  /** The files it adds, replaces, describes anew or removes, against the version it was made
   * from. A settled proposal keeps no files: the document has them. */
  const files = $derived.by(() => {
    if (!pending) return []
    const before: DocumentFile[] = view.before?.files ?? []
    const said: string[] = []
    for (const file of view.files) {
      const was = named(before, file.name)
      if (!was) said.push(`+ ${file.name}`)
      else if (was.hash !== file.hash) said.push(`${file.name}: replaced`)
      else if (was.description !== file.description) said.push(`${file.name}: its description`)
    }
    for (const file of before) {
      if (!named(view.files, file.name)) said.push(`− ${file.name}`)
    }
    return said
  })

  /** The document changed, or was made, since the model proposed this. */
  const stale = $derived(pending && view.current_version !== view.base_version)

  const STATES = {
    pending: 'Waiting for you',
    approved: 'Approved',
    rejected: 'Rejected',
    superseded: 'Replaced',
  } as const
</script>

<article class="proposal is-{view.state}" aria-label="Proposal: {view.document_type} {view.topic}">
  <div class="proposal__head">
    <Icon name="layers" size="sm" />
    <span>
      {isNew ? 'New' : 'Change to'}
      {view.document_type} <b>{view.topic}</b>
    </span>
    <span class="badge" class:badge--plain={!pending}>{STATES[view.state]}</span>
  </div>
  {#if view.why}<p class="proposal__why">{view.why}</p>{/if}

  {#if list.length}
    <ul class="proposal__changes">
      {#each shown as change (change.path)}
        <li>
          <code>{change.path}</code>
          {#if change.kind === 'removed'}
            <span class="was">{shortText(change.before)}</span> <small>removed</small>
          {:else if change.kind === 'added'}
            <span class="is">{shortText(change.after)}</span>
          {:else}
            <span class="was">{shortText(change.before)}</span> →
            <span class="is">{shortText(change.after)}</span>
          {/if}
        </li>
      {/each}
    </ul>
    {#if list.length > LISTED}
      <button class="linklike" onclick={() => (showAll = !showAll)}>
        {showAll ? 'Show fewer' : `Show all ${list.length} changes`}
      </button>
    {/if}
  {:else if pending && !files.length}
    <p class="sub">{isNew ? 'An empty document.' : 'The order of its keys or files.'}</p>
  {/if}
  {#if files.length}
    <p class="proposal__files"><Icon name="file" size="xs" />{files.join(', ')}</p>
  {/if}

  {#if stale && isNew}
    <p class="notice">
      A {view.document_type} "{view.topic}" was made since: approving changes it as this proposes, where it doesn't
      clash.
    </p>
  {:else if stale}
    <p class="notice">
      The document changed since this was proposed: it is version {view.current_version} now. Approving makes the same
      changes to it, where it hasn't changed them too.
    </p>
  {/if}

  {#if pending}
    <div class="row proposal__actions">
      <button class="sbtn sbtn--primary" disabled={busy} onclick={onapprove}>
        <Icon name="check" size="sm" />Approve
      </button>
      <button class="sbtn" disabled={busy} onclick={onedit}>Edit, then approve</button>
      <button class="sbtn" disabled={busy} onclick={onreject}>Reject</button>
    </div>
  {:else if view.state === 'approved'}
    <p class="sub">
      Saved as version {view.version}{view.edited ? ', as you edited it' : ''}.
    </p>
  {:else if view.state === 'rejected'}
    <p class="sub">The document stays as it was.</p>
  {:else}
    <p class="sub">A later proposal of the same document in this chat took its place.</p>
  {/if}
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
</article>

<style>
  .proposal {
    display: grid;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 13px;
  }
  .proposal.is-pending {
    border-color: var(--accent);
  }
  .proposal__head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .proposal__head span:first-of-type {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .proposal__head .badge {
    margin-left: auto;
    flex: none;
  }
  .proposal__why {
    margin: 0;
    color: var(--ink-soft);
  }
  .proposal__changes {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 3px;
  }
  .proposal__changes li {
    overflow-wrap: anywhere;
  }
  .proposal__changes code {
    margin-right: 6px;
  }
  .was {
    color: var(--del);
    text-decoration: line-through;
  }
  .is {
    color: var(--ink-soft);
  }
  .proposal__files {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--ink-muted);
  }
  .proposal p.sub,
  .proposal p.notice,
  .proposal p.problem {
    margin: 0;
  }
  .proposal__actions {
    gap: 6px;
  }
  .linklike {
    justify-self: start;
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    cursor: pointer;
  }
</style>
