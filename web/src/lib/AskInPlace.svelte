<script lang="ts">
  // Asks before something small is deleted, where the thing is, in place of its button or its row.
  // Cancel has the focus. Escape takes the question back, and goes no further: the page's own
  // Escape stops a reply (views/Chat.svelte), and the sidebar's puts it away.
  interface Props {
    question: string
    /** what the question is about, for who can't see where it stands */
    label: string
    /** in the sidebar it takes the row's place; under a message, its button's */
    row?: boolean
    /** a tooltip on the question, which a row may have to cut short */
    title?: string
    disabled?: boolean
    onyes: () => void
    onno: () => void
    /** the classes of the row it stands in for */
    kind?: string
  }

  let {
    question,
    label,
    row = false,
    title,
    disabled = false,
    onyes,
    onno,
    kind = '',
  }: Props = $props()

  function cancelOnEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape') return
    event.preventDefault()
    event.stopPropagation()
    onno()
  }

  function focusOnShow(button: HTMLButtonElement) {
    button.focus()
  }
</script>

<div class="ask {kind}" class:row-ask={row} role="group" aria-label={label}>
  <span {title}>{question}</span>
  <button class="sbtn sbtn--danger" {disabled} onclick={onyes} onkeydown={cancelOnEscape}
    >Delete</button
  >
  <button class="sbtn" use:focusOnShow onclick={onno} onkeydown={cancelOnEscape}>Cancel</button>
</div>

<style>
  .ask {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
    color: var(--ink-soft);
  }
  .ask span {
    margin: 0 4px;
  }
  .ask .sbtn {
    height: 28px;
    padding: 0 10px;
    font-size: 12.5px;
  }
  .row-ask {
    display: flex;
    height: 36px;
    padding: 0 6px 0 10px;
    border-radius: 10px;
    background: var(--surface-2);
    color: inherit;
    white-space: nowrap;
  }
  .row-ask span {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .row-ask .sbtn {
    height: 26px;
    padding: 0 9px;
    font-size: 12px;
  }
</style>
