<script lang="ts">
  // Settings' "Documents": the limits on what the model reads of the user's documents in an
  // answer, what it proposes, and what a document carries.
  import { go } from './router.svelte'
  import {
    DOCUMENT_FILE_MB,
    DOCUMENT_FILES,
    DOCUMENT_PROPOSALS,
    DOCUMENT_READS,
    DOCUMENTS_LISTED,
    DOCUMENTS_READ_CHARS,
    settings,
    within,
    type Settings,
  } from './settings.svelte'

  type Limit =
    | 'documentsListed'
    | 'documentReads'
    | 'documentsReadChars'
    | 'documentFiles'
    | 'documentFileMb'
    | 'documentProposals'
  type Bounds = { default: number; least: number; most: number }

  function set(key: Limit, bounds: Bounds, input: HTMLInputElement) {
    ;(settings as Pick<Settings, Limit>)[key] = within(input.valueAsNumber, bounds)
    input.value = String(settings[key])
  }
</script>

<div class="card form" id="documents">
  <h2 class="h2">Documents</h2>
  <p class="sub" style="margin:0">
    The model searches and reads the documents you keep on the <button class="linklike" onclick={() => go('documents')}
      >Documents</button
    > page while it answers, and proposes changes to them that wait for your approval.
  </p>
  <div class="grid2">
    {@render limit('documents-listed', 'Documents a search lists', 'documentsListed', DOCUMENTS_LISTED)}
    {@render limit('document-reads', 'Searches and reads in one answer', 'documentReads', DOCUMENT_READS)}
    {@render limit(
      'documents-read-chars',
      'Characters one read gives',
      'documentsReadChars',
      DOCUMENTS_READ_CHARS,
      'a longer document is read a part at a time',
    )}
    {@render limit('document-files', 'Files a document carries', 'documentFiles', DOCUMENT_FILES)}
    {@render limit('document-file-mb', "A file's size", 'documentFileMb', DOCUMENT_FILE_MB, 'MB')}
    {@render limit('document-proposals', 'Changes proposed in one answer', 'documentProposals', DOCUMENT_PROPOSALS)}
  </div>
</div>

{#snippet limit(id: string, label: string, key: Limit, bounds: Bounds, unit = '')}
  <div class="field">
    <label for={id}>{label} <small>{unit ? unit + ', ' : ''}up to {bounds.most.toLocaleString()}</small></label>
    <input
      {id}
      class="input"
      type="number"
      min={bounds.least}
      max={bounds.most}
      value={settings[key]}
      onchange={(e) => set(key, bounds, e.currentTarget)}
    />
  </div>
{/snippet}

<style>
  .linklike {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    cursor: pointer;
  }
</style>
