<script lang="ts">
  // A document's versions, the latest first, each with what changed from the one before it.
  // Restore brings one back as the newest version: nothing is lost.
  import { type DocumentVersion } from '../doc-store.svelte'
  import Icon from '../Icon.svelte'
  import { changes, shortText } from '../json-doc'

  let {
    versions,
    current,
    onrestore,
  }: {
    versions: DocumentVersion[]
    /** the version in use */
    current: number
    onrestore: (version: number) => void
  } = $props()

  /** each of a version's files, by its name and bytes */
  const fileKeys = (v: DocumentVersion) => v.files.map((f) => `${f.name} ${f.hash}`)

  const when = (ms: number) =>
    new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })

  /** what changed in `versions[i]` from the version before it: its keys' values, its files,
   * and what neither shows, as the order of its keys */
  function changed(i: number) {
    const version = versions[i]!
    const before = versions[i + 1]
    if (!before) return { first: true, list: [], files: [] as string[], other: null }
    const files = [
      ...version.files
        .filter((f) => !fileKeys(before).includes(`${f.name} ${f.hash}`))
        .map((f) => `+ ${f.name}`),
      ...before.files
        .filter((f) => !fileKeys(version).includes(`${f.name} ${f.hash}`))
        .map((f) => `− ${f.name}`),
      ...version.files
        .filter((f) =>
          before.files.some(
            (b) => b.name === f.name && b.hash === f.hash && b.description !== f.description,
          ),
        )
        .map((f) => `${f.name}: its description`),
    ]
    const list = changes(before.document, version.document)
    let other: string | null = null
    if (!list.length && !files.length) {
      if (JSON.stringify(before.document) !== JSON.stringify(version.document))
        other = 'The order of its keys.'
      else if (JSON.stringify(before.files) !== JSON.stringify(version.files))
        other = 'The order of its files.'
    }
    return { first: false, list, files, other }
  }
</script>

<ol class="history" aria-label="Versions">
  {#each versions as version, i (version.version)}
    {@const what = changed(i)}
    <li class="history__version">
      <div class="history__head">
        <b>Version {version.version}</b>
        <small>{when(version.saved)}</small>
        {#if version.version === current}
          <span class="badge badge--plain">In use</span>
        {:else}
          <button class="sbtn" onclick={() => onrestore(version.version)}>
            <Icon name="retry" size="sm" />Restore
          </button>
        {/if}
      </div>
      {#if what.first}
        <p class="sub">The first version.</p>
      {:else if what.other}
        <p class="sub">{what.other}</p>
      {:else if !what.list.length && !what.files.length}
        <p class="sub">The same as version {versions[i + 1]!.version}.</p>
      {:else}
        <ul class="history__changes">
          {#each what.list as change (change.path)}
            <li class="is-{change.kind}">
              <code>{change.path}</code>
              {#if change.kind === 'added'}
                added: {shortText(change.after)}
              {:else if change.kind === 'removed'}
                removed: <s>{shortText(change.before)}</s>
              {:else}
                <s>{shortText(change.before)}</s> → {shortText(change.after)}
              {/if}
            </li>
          {/each}
          {#each what.files as file (file)}<li class="is-file">{file}</li>{/each}
        </ul>
      {/if}
    </li>
  {/each}
</ol>

<style>
  .history {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .history__version {
    display: grid;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface-2);
  }
  .history__head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .history__head small {
    margin-right: auto;
    color: var(--ink-muted);
  }
  .history__version .sub {
    margin: 0;
  }
  .history__changes {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 13px;
    overflow-wrap: anywhere;
  }
  .history__changes code {
    margin-right: 4px;
  }
  .is-added code,
  .is-file {
    color: var(--accent-text);
  }
  .is-removed code {
    color: var(--del);
  }
  s {
    color: var(--ink-muted);
  }
</style>
