<script lang="ts">
  // Documents: what the user keeps for the model to read, by type and topic. The list beside
  // the editor; the editor works on a copy of the document, which Save makes a version of. Its
  // fields are drawn from its JSON, whatever the type; the JSON tab edits the JSON itself, and
  // History shows every version, any of which can be brought back. The copy is kept while
  // another page is shown (doc-store.svelte.ts); whatever would replace it asks first.
  //
  // The model's proposals that wait for the user are listed above, each a card to approve,
  // reject, or open here to edit: then Approve saves it as edited.
  import { onMount } from 'svelte'
  import DocumentFiles from '../lib/documents/DocumentFiles.svelte'
  import DocumentHistory from '../lib/documents/DocumentHistory.svelte'
  import JsonFields from '../lib/documents/JsonFields.svelte'
  import ProposalCards from '../lib/documents/ProposalCards.svelte'
  import {
    approveProposal,
    closeEditor,
    createDocument,
    deleteDocument,
    documentMatches,
    documents,
    documentsByType,
    documentsView,
    documentVersions,
    draftOf,
    editing,
    editProposal,
    hasChanges,
    importDocuments,
    loadDocuments,
    loadProposals,
    proposals,
    readDocument,
    restoreVersion,
    saveDocument,
    type DocumentVersion,
    type ProposalView,
    type StoredDocument,
  } from '../lib/doc-store.svelte'
  import { exportDocuments } from '../lib/export'
  import Icon from '../lib/Icon.svelte'
  import { isObject, typeFrom, validTopic, validType, type JsonObject } from '../lib/json-doc'

  const TOPIC_RULE =
    "A topic can't be empty, start with a dot, hold a slash, or be longer than 100 characters (200 bytes)."
  const TYPE_RULE = 'A type is a short name: letters, digits and _, starting with a letter.'

  let query = $state('')
  /** the document open, as saved, and the copy being edited */
  const saved = $derived(editing.saved)
  const draft = $derived(editing.draft)
  /** the proposal being edited, to approve as edited */
  const proposal = $derived(editing.proposal)
  let tab = $state<'fields' | 'json' | 'history'>('fields')
  /** the JSON tab's text, and why it isn't a document, when it isn't */
  let jsonText = $state(editing.draft ? JSON.stringify(editing.draft.document, null, 2) : '')
  let jsonProblem = $state<string | null>(null)
  let versions = $state<DocumentVersion[]>([])
  let saving = $state(false)
  /** what went wrong last, or what was done, under the editor */
  let problem = $state<string | null>(null)
  let note = $state<string | null>(null)
  /** why the last import or export failed, under the list */
  let listProblem = $state<string | null>(null)
  let importPicker = $state<HTMLInputElement>()
  let importing = $state(false)

  let newDialog: HTMLDialogElement
  let newType = $state('')
  let newTopic = $state('')
  let newProblem = $state<string | null>(null)
  let deleteDialog: HTMLDialogElement
  /** what to do once the changes not saved are discarded, as the user is asked */
  let afterDiscard: (() => void) | null = null
  let leaveDialog: HTMLDialogElement
  /** the first document is open: a step's request opens another from then on */
  let ready = false

  const groups = $derived(
    documentsByType(documents.items.filter((item) => documentMatches(item, query))),
  )
  const types = $derived(documentsByType(documents.items).map(([type]) => type))
  const dirty = $derived(hasChanges())

  onMount(async () => {
    await Promise.all([loadDocuments(), loadProposals()])
    const wanted = documentsView.open
    const proposed = documentsView.edit
    documentsView.open = documentsView.edit = null
    const kept =
      editing.proposal || (editing.saved && documents.items.some((d) => d.id === editing.saved?.id))
    if (!kept) closeEditor()
    if (proposed) chooseProposal(proposed)
    else if (wanted) choose(wanted)
    else if (!kept && documents.items[0]) await open(documents.items[0].id)
    ready = true
  })

  // a reply's step asks for a document, or a card for a proposal, while the view is shown
  $effect(() => {
    const wanted = documentsView.open
    const proposed = documentsView.edit
    if ((!wanted && !proposed) || !ready) return
    documentsView.open = documentsView.edit = null
    if (proposed) chooseProposal(proposed)
    else if (wanted) choose(wanted)
  })

  const reason = (error: unknown) => (error instanceof Error ? error.message : String(error))

  /** Does `then`, which replaces the copy being edited: at once when it has no changes, else
   * once the user agrees to discard them. */
  function unlessChanged(then: () => void) {
    if (!hasChanges()) return then()
    afterDiscard = then
    leaveDialog.showModal()
  }

  /** Opens a document, asking first when the one open has changes. */
  function choose(id: string) {
    if (id === saved?.id && !proposal) return
    unlessChanged(() => void open(id))
  }

  /** Opens a proposal to edit, then approve, asking first when what is open has changes. */
  function chooseProposal(view: ProposalView) {
    if (view.id === proposal?.id) return
    unlessChanged(async () => {
      problem = note = null
      tab = 'fields'
      try {
        await editProposal(view)
        jsonText = JSON.stringify(view.document, null, 2)
        jsonProblem = null
      } catch (error) {
        problem = `Couldn’t open the proposal. ${reason(error)}`.trim()
      }
    })
  }

  /** Opens a document as it is saved now. */
  async function open(id: string) {
    problem = note = null
    try {
      show(await readDocument(id))
    } catch (error) {
      problem = `Couldn’t open the document. ${reason(error)}`.trim()
    }
  }

  /** Shows a document as saved, its copy to edit fresh. */
  function show(document: StoredDocument) {
    editing.proposal = null
    editing.saved = document
    editing.draft = draftOf(document)
    jsonText = JSON.stringify(document.document, null, 2)
    jsonProblem = null
    if (tab === 'history') void loadVersions()
  }

  async function loadVersions() {
    if (!saved) return
    try {
      versions = await documentVersions(saved.id)
    } catch (error) {
      problem = `Couldn’t read the versions. ${reason(error)}`.trim()
    }
  }

  function showTab(next: typeof tab) {
    // text that isn't JSON yet stays for the user to finish
    if (next === 'json' && draft && !jsonProblem) {
      jsonText = JSON.stringify($state.snapshot(draft.document), null, 2)
    }
    if (next === 'history') void loadVersions()
    tab = next
  }

  /** The JSON tab's text, taken as the document when it is one. */
  function editJson(text: string) {
    jsonText = text
    if (!draft) return
    try {
      const parsed: unknown = JSON.parse(text)
      if (!isObject(parsed as JsonObject)) {
        jsonProblem = 'A document is a JSON object: { … }.'
        return
      }
      draft.document = parsed as JsonObject
      jsonProblem = null
    } catch (error) {
      jsonProblem = `The JSON tab's text isn't JSON yet: ${reason(error)}`
    }
  }

  async function save() {
    if (!saved || !draft || jsonProblem) return
    if (proposal) return approveEdited()
    const type = typeFrom(draft.document_type)
    if (!validType(type)) {
      problem = TYPE_RULE
      return
    }
    if (!validTopic(draft.topic.trim())) {
      problem = TOPIC_RULE
      return
    }
    saving = true
    problem = note = null
    try {
      const edit = $state.snapshot(draft)
      const done = await saveDocument(saved.id, {
        ...edit,
        document_type: type,
        topic: edit.topic.trim(),
        base_version: saved.version,
      })
      const made = done.version !== saved.version
      show(done)
      note = made ? `Saved as version ${done.version}.` : 'Saved.'
    } catch (error) {
      problem = `Couldn’t save it. ${reason(error)}`.trim()
    }
    saving = false
  }

  /** Approves the proposal being edited, as edited: its type and topic stay the proposal's. */
  async function approveEdited() {
    if (!proposal || !draft) return
    saving = true
    problem = note = null
    try {
      const edit = $state.snapshot(draft)
      const done = await approveProposal(proposal.id, { document: edit.document, files: edit.files })
      show(done)
      note = `Approved as you edited it: version ${done.version}.`
    } catch (error) {
      problem = `Couldn’t approve it. ${reason(error)}`.trim()
    }
    saving = false
  }

  /** Drops the changes: the document as it is saved now, which may be newer than the one the
   * changes began from. A proposal being edited is left to wait, as it was. */
  async function discard() {
    if (proposal) {
      const back = saved?.id || documents.items[0]?.id
      closeEditor()
      if (back) await open(back)
      return
    }
    if (saved) await open(saved.id)
  }

  function askRestore(version: number) {
    unlessChanged(() => void restore(version))
  }

  async function restore(version: number) {
    if (!saved) return
    problem = note = null
    try {
      show(await restoreVersion(saved.id, version))
      await loadVersions()
      note = `Version ${version} is back, as version ${editing.saved?.version}.`
    } catch (error) {
      problem = `Couldn’t restore it. ${reason(error)}`.trim()
    }
  }

  function askNew() {
    unlessChanged(() => {
      newType = saved?.document_type ?? types[0] ?? ''
      newTopic = ''
      newProblem = null
      newDialog.showModal()
    })
  }

  async function makeNew() {
    const type = typeFrom(newType)
    const topic = newTopic.trim()
    if (!validType(type)) {
      newProblem = TYPE_RULE
      return
    }
    if (!validTopic(topic)) {
      newProblem = TOPIC_RULE
      return
    }
    try {
      const id = await createDocument(type, topic)
      newDialog.close()
      query = ''
      await open(id)
    } catch (error) {
      newProblem = reason(error)
    }
  }

  async function remove() {
    if (!saved) return
    try {
      await deleteDocument(saved.id)
      deleteDialog.close()
      const next = documents.items[0]?.id
      if (next) await open(next)
    } catch (error) {
      problem = `Couldn’t delete it. ${reason(error)}`.trim()
      deleteDialog.close()
    }
  }

  async function saveType(type: string) {
    listProblem = null
    try {
      await exportDocuments(type)
    } catch (error) {
      listProblem = `Couldn’t export the ${type} documents. ${reason(error)}`.trim()
    }
  }

  /** Imports a zip file: an import may change the document open, so its changes go first. */
  function askImport() {
    unlessChanged(() => importPicker?.click())
  }

  async function picked(e: Event & { currentTarget: HTMLInputElement }) {
    const zip = e.currentTarget.files?.[0]
    e.currentTarget.value = ''
    if (!zip) return
    listProblem = null
    importing = true
    try {
      const done = await importDocuments(zip)
      const parts = [
        done.added && `${done.added} added`,
        done.updated && `${done.updated} updated, their earlier versions kept`,
      ].filter(Boolean)
      listProblem = `Imported ${done.document_type}: ${parts.join(', ') || 'nothing'}.`
      const next = saved?.id ?? documents.items[0]?.id
      if (next) await open(next)
    } catch (error) {
      listProblem = `Couldn’t import ${zip.name}. ${reason(error)}`.trim()
    }
    importing = false
  }
</script>

<div class="page__body library-page">
  <div class="wrap">
    {#if proposals.pending.length}
      <section class="card doc-proposals" aria-label="Proposals">
        <h2 class="h3">Proposed by the model</h2>
        <p class="sub">Nothing changes until you approve a proposal, as it is or as you edit it.</p>
        <ProposalCards ids={proposals.pending.map((p) => p.id)} />
      </section>
    {/if}
    {#if proposals.error}<p class="notice" role="alert">{proposals.error}</p>{/if}
    {#if documents.items.length || proposal}
      <div class="library">
        <section class="card library-list" aria-label="Documents">
          <div class="library-list__tools">
            <label class="navsearch">
              <Icon name="search" size="sm" />
              <input type="search" aria-label="Search documents" placeholder="Search documents" bind:value={query} />
            </label>
            <button class="sbtn sbtn--primary" onclick={askNew}><Icon name="plus" size="sm" />New document</button>
            {@render importButton(true)}
          </div>
          {#each groups as [type, items] (type)}
            <div class="doc-type">
              <span class="doc-type__name">{type}</span>
              <small>{items.length}</small>
              <button
                class="btn-icon"
                aria-label="Export the {type} documents"
                title="Export: save them with their files as a zip file"
                onclick={() => saveType(type)}
              >
                <Icon name="download" size="sm" />
              </button>
            </div>
            {#each items as item (item.id)}
              <div class="library-row" class:current={item.id === saved?.id}>
                <button class="menu__item" aria-pressed={item.id === saved?.id} onclick={() => choose(item.id)}>
                  <span class="menu__icon"><Icon name="file" size="sm" /></span>
                  <span class="menu__text">
                    <b title={item.topic}>{item.topic}</b>
                    <small>{item.aliases.length ? 'also ' + item.aliases.join(', ') : `version ${item.version}`}</small>
                  </span>
                </button>
              </div>
            {/each}
          {:else}
            <p class="sub library-list__empty">No matching documents.</p>
          {/each}
          {#if listProblem}<p class="notice library-list__problem" role="status">{listProblem}</p>{/if}
          <p class="sub library-list__note">
            The model searches these and reads what an answer needs. A document can name the LoRAs it's about in
            <code>anchors</code>, as <code>lora:name</code>, so the model is pointed to it when it uses one.
          </p>
        </section>

        {#if saved && draft}
          <section class="card form doc-editor" aria-label="Document editor">
            {#if proposal}
              <p class="notice doc-editor__proposal" role="status">
                The model's proposal{#if proposal.why}: {proposal.why}{/if}. Approve saves it as you edit it; Cancel
                leaves it waiting.
                {#if saved.version && saved.version !== proposal.base_version}
                  The document changed since it was proposed: approving replaces version {saved.version} with this.
                {/if}
              </p>
            {/if}
            <div class="doc-editor__names">
              <label class="field">
                <span>Type</span>
                <input class="input" list="document-types" bind:value={draft.document_type} disabled={!!proposal} />
              </label>
              <label class="field">
                <span>Topic <small>what it's about: a name, a title</small></span>
                <input class="input" bind:value={draft.topic} disabled={!!proposal} />
              </label>
            </div>

            <div class="doc-tabs" role="tablist" aria-label="Document">
              <button role="tab" aria-selected={tab === 'fields'} onclick={() => showTab('fields')}>Fields</button>
              <button role="tab" aria-selected={tab === 'json'} onclick={() => showTab('json')}>JSON</button>
              {#if saved.version && !proposal}
                <button role="tab" aria-selected={tab === 'history'} onclick={() => showTab('history')}>
                  History <small>v{saved.version}</small>
                </button>
              {/if}
            </div>

            {#if tab === 'fields'}
              <JsonFields group={draft.document} />
              <DocumentFiles files={draft.files} />
            {:else if tab === 'json'}
              <label class="field">
                <span>JSON <small>the document as the model reads it</small></span>
                <textarea
                  class="area doc-json"
                  rows="20"
                  spellcheck="false"
                  value={jsonText}
                  oninput={(e) => editJson(e.currentTarget.value)}
                ></textarea>
              </label>
            {:else}
              <DocumentHistory {versions} current={saved.version} onrestore={askRestore} />
            {/if}

            {#if tab !== 'history'}
              <div class="row doc-editor__actions">
                {#if proposal}
                  <button class="sbtn sbtn--primary" disabled={saving || !!jsonProblem} onclick={save}>
                    {saving ? 'Approving…' : 'Approve'}
                  </button>
                  <button class="sbtn" disabled={saving} onclick={discard}>Cancel</button>
                {:else}
                  <button class="sbtn sbtn--primary" disabled={!dirty || saving || !!jsonProblem} onclick={save}>
                    {saving ? 'Saving…' : 'Save'}
                  </button>
                  <button class="sbtn" disabled={!dirty || saving} onclick={discard}>Discard changes</button>
                  {#if dirty}<small class="doc-editor__state">Not saved yet</small>{/if}
                  <button class="sbtn library-row__delete doc-editor__delete" onclick={() => deleteDialog.showModal()}>
                    <Icon name="trash" size="sm" />Delete
                  </button>
                {/if}
              </div>
            {/if}
            {#if jsonProblem}<p class="problem" role="alert">{jsonProblem}</p>{/if}
            {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
            {#if note}<p class="sub doc-editor__note" role="status">{note}</p>{/if}
          </section>
        {:else if problem}
          <p class="notice" role="alert">{problem}</p>
        {/if}
      </div>
    {:else if documents.loaded}
      <section class="card library-empty">
        <span class="menu__icon"><Icon name="file" /></span>
        <h1 class="h2">Documents</h1>
        <p class="sub">
          Documents hold what you want the model to know about the things you work with: a character's look and
          how to prompt for them, a project's notes, a recipe. Each has a type, such as character_bible, and a topic,
          such as a name. The model searches them and reads what an answer needs. It can propose a change, with the type's skill, and nothing changes until you approve it.
        </p>
        <div class="row">
          <button class="sbtn sbtn--primary" onclick={askNew}><Icon name="plus" size="sm" />New document</button>
          {@render importButton(false)}
        </div>
        {#if listProblem}<p class="notice" role="status">{listProblem}</p>{/if}
        {#if documents.error}<p class="notice" role="alert">{documents.error}</p>{/if}
      </section>
    {/if}
  </div>
</div>

<datalist id="document-types">
  {#each types as type (type)}<option value={type}></option>{/each}
</datalist>

{#snippet importButton(compact: boolean)}
  <button
    class={compact ? 'btn-icon' : 'sbtn'}
    aria-label="Import documents"
    title="Import documents from a zip file an export made"
    disabled={importing}
    onclick={askImport}
  >
    <Icon name="upload" size="sm" />{#if !compact}Import{/if}
  </button>
{/snippet}

<input type="file" accept=".zip,application/zip" hidden aria-label="Documents to import" bind:this={importPicker} onchange={picked} />

<dialog class="card library-delete" aria-labelledby="document-new-title" bind:this={newDialog}>
  <form
    class="form"
    onsubmit={(e) => {
      e.preventDefault()
      void makeNew()
    }}
  >
    <h2 class="h2" id="document-new-title">New document</h2>
    <label class="field">
      <span>Type <small>a short name, as character_bible or recipe</small></span>
      <input class="input" list="document-types" bind:value={newType} />
    </label>
    <label class="field">
      <span>Topic <small>what it's about: a name, a title</small></span>
      <input class="input" bind:value={newTopic} />
    </label>
    <p class="sub">A new document of a type has the fields of the type's latest one, empty.</p>
    {#if newProblem}<p class="problem" role="alert">{newProblem}</p>{/if}
    <div class="row">
      <button type="button" class="sbtn" onclick={() => newDialog.close()}>Cancel</button>
      <button class="sbtn sbtn--primary">Make it</button>
    </div>
  </form>
</dialog>

<dialog class="card library-delete" aria-labelledby="document-delete-title" bind:this={deleteDialog}>
  <h2 class="h2" id="document-delete-title">Delete {saved?.topic ?? 'the document'}?</h2>
  <p class="sub">It goes with all its versions and files. Replies that read it keep what they read.</p>
  <div class="row">
    <form method="dialog"><button class="sbtn">Cancel</button></form>
    <button class="sbtn library-row__delete" onclick={remove}>Delete document</button>
  </div>
</dialog>

<dialog class="card library-delete" aria-labelledby="document-leave-title" bind:this={leaveDialog}>
  {#if proposal}
    <h2 class="h2" id="document-leave-title">Leave the proposal?</h2>
    <p class="sub">The proposal of {proposal.topic} keeps waiting for you, as the model made it.</p>
  {:else}
    <h2 class="h2" id="document-leave-title">Discard your changes?</h2>
    <p class="sub">{saved?.topic} has changes that aren't saved.</p>
  {/if}
  <div class="row">
    <form method="dialog"><button class="sbtn">Keep editing</button></form>
    <button
      class="sbtn library-row__delete"
      onclick={() => {
        const then = afterDiscard
        afterDiscard = null
        jsonProblem = null
        if (editing.proposal) closeEditor()
        else if (editing.saved) editing.draft = draftOf(editing.saved)
        leaveDialog.close()
        then?.()
      }}>{proposal ? 'Leave it' : 'Discard changes'}</button
    >
  </div>
</dialog>

<style>
  .doc-proposals {
    display: grid;
    gap: 4px;
    margin-bottom: 16px;
  }
  .doc-proposals h2,
  .doc-proposals p {
    margin: 0;
  }
  .doc-type {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 10px 8px 2px 12px;
  }
  .doc-type__name {
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--ink-soft);
  }
  .doc-type small {
    margin-right: auto;
    color: var(--ink-muted);
    font-size: 12px;
  }
  .doc-type .btn-icon {
    width: 28px;
    height: 28px;
  }
  .doc-editor__names {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 2fr);
    gap: 12px;
  }
  .doc-tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--line);
  }
  .doc-tabs button {
    padding: 8px 12px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--ink-muted);
    font: inherit;
    font-size: 13.5px;
    cursor: pointer;
  }
  .doc-tabs button[aria-selected='true'] {
    border-bottom-color: var(--accent);
    color: var(--ink);
  }
  .doc-tabs small {
    color: var(--ink-muted);
  }
  .doc-json {
    font-family: var(--mono, monospace);
    font-size: 13px;
    min-height: 320px;
  }
  .doc-editor__actions {
    align-items: center;
  }
  .doc-editor__state {
    color: var(--ink-muted);
  }
  .doc-editor__delete {
    margin-left: auto;
  }
  .doc-editor__note {
    margin: 0;
  }
  .library-list__note code {
    font-size: 12px;
  }
  @container (max-width: 560px) {
    .doc-editor__names {
      grid-template-columns: 1fr;
    }
  }
</style>
