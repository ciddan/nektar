<script lang="ts">
  // What the user could send next, as the model suggested after its reply (the system prompt's
  // "Suggest replies"). Choosing one puts it in the message box, to send as it is or change first.
  import { composer } from './drafts.svelte'

  let { suggestions }: { suggestions: string[] } = $props()

  function choose(suggestion: string) {
    const draft = composer.draft
    // what was written already stays, the suggestion on a line after it
    draft.text = draft.text.trim() ? `${draft.text.trimEnd()}\n${suggestion}` : suggestion
    const box = document.querySelector<HTMLTextAreaElement>('.composer textarea')
    if (!box) return
    box.focus()
    // the caret after the text, once the box shows it
    requestAnimationFrame(() => box.setSelectionRange(box.value.length, box.value.length))
  }
</script>

<div class="suggestions" role="group" aria-label="Suggested replies">
  {#each suggestions as suggestion, k (k)}
    <button class="suggestion" title="Put this in the message box" onclick={() => choose(suggestion)}>
      {suggestion}
    </button>
  {/each}
</div>

<style>
  .suggestions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .suggestion {
    max-width: 100%;
    padding: 6px 12px;
    border: 1px solid var(--line);
    border-radius: 11px;
    background: var(--surface);
    color: var(--ink-soft);
    font: inherit;
    font-size: 13.5px;
    line-height: 1.35;
    text-align: start;
    cursor: pointer;
  }
  .suggestion:hover {
    background: var(--surface-2);
    color: var(--ink);
  }
  .suggestion:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
