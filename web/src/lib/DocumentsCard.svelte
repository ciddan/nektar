<script lang="ts">
  // Settings' "Documents": the limits on what the model reads of the user's documents in an
  // answer, what it proposes, and what a document carries.
  import LimitField from './LimitField.svelte'
  import type { Bounds } from './limits'
  import { go } from './router.svelte'

  const upTo = ({ most }: Bounds) => `up to ${most.toLocaleString()}`
</script>

<div class="card form" id="documents">
  <h2 class="h2">Documents</h2>
  <p class="sub" style="margin:0">
    The model searches and reads the documents you keep on the <button class="linklike" onclick={() => go('documents')}
      >Documents</button
    > page while it answers, and proposes changes to them that wait for your approval.
  </p>
  <div class="grid2">
    <LimitField
      id="documents-listed"
      limit="documentsListed"
      label="Documents a search lists"
      hint={upTo}
    />
    <LimitField
      id="document-reads"
      limit="documentReads"
      label="Searches and reads in one answer"
      hint={upTo}
    />
    <LimitField
      id="documents-read-chars"
      limit="documentsReadChars"
      label="Characters one read gives"
      hint={(bounds) => `a longer document is read a part at a time, ${upTo(bounds)}`}
    />
    <LimitField
      id="document-files"
      limit="documentFiles"
      label="Files a document carries"
      hint={upTo}
    />
    <LimitField
      id="document-file-mb"
      limit="documentFileMb"
      label="A file's size"
      hint={(bounds) => `MB, ${upTo(bounds)}`}
    />
    <LimitField
      id="document-proposals"
      limit="documentProposals"
      label="Changes proposed in one answer"
      hint={upTo}
    />
  </div>
</div>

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
