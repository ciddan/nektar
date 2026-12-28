<script lang="ts">
  // Deletes a message, once asked in place. The messages after it stay.
  import { answeringHere } from './chat.svelte'
  import { deleteMessage, store, type Msg } from './convs.svelte'
  import Icon from './Icon.svelte'

  let { msg }: { msg: Msg } = $props()

  let asking = $state(false)
  // a reply being written here goes on from the shown branch
  const locked = $derived(answeringHere())

  function remove() {
    asking = false
    if (store.cur && !locked) deleteMessage(store.cur, msg)
  }

  /** Escape takes the question back, and is marked as handled: the chat's own Escape, which
   * stops a reply (views/Chat.svelte), leaves it alone. */
  function cancelOnEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape') return
    event.preventDefault()
    asking = false
  }

  function focusOnShow(button: HTMLButtonElement) {
    button.focus()
  }
</script>

{#if asking}
  <span class="ask" role="group" aria-label="Delete this message?">
    <span class="ask__text">Delete this message?</span>
    <button class="sbtn ask__delete" disabled={locked} onclick={remove} onkeydown={cancelOnEscape}
      >Delete</button
    >
    <button
      class="sbtn"
      use:focusOnShow
      onclick={() => (asking = false)}
      onkeydown={cancelOnEscape}>Cancel</button
    >
  </span>
{:else}
  <button
    class="btn-icon"
    title={locked ? 'Nektar is answering in this chat' : 'Delete this message'}
    disabled={locked}
    onclick={() => (asking = true)}><Icon name="trash" size="sm" /></button
  >
{/if}

<style>
  .ask {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
    color: var(--ink-soft);
  }
  .ask__text {
    margin: 0 4px;
  }
  .ask .sbtn {
    height: 28px;
    padding: 0 10px;
    font-size: 12.5px;
  }
  .ask__delete:not(:disabled) {
    color: var(--del);
  }
</style>
