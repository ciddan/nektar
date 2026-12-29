<script lang="ts">
  // Deletes a message, once asked in place. The messages after it stay.
  import AskInPlace from './AskInPlace.svelte'
  import { answeringHere } from './turn-state.svelte'
  import { deleteMessage, store } from './convs.svelte'
  import type { Msg } from './conv-types'
  import Icon from './Icon.svelte'

  let { msg }: { msg: Msg } = $props()

  let asking = $state(false)
  // a reply being written here goes on from the shown branch
  const locked = $derived(answeringHere())

  function remove() {
    asking = false
    if (store.cur && !locked) deleteMessage(store.cur, msg)
  }
</script>

{#if asking}
  <AskInPlace
    question="Delete this message?"
    label="Delete this message?"
    disabled={locked}
    onyes={remove}
    onno={() => (asking = false)}
  />
{:else}
  <button
    class="btn-icon"
    title={locked ? 'Nektar is answering in this chat' : 'Delete this message'}
    disabled={locked}
    onclick={() => (asking = true)}><Icon name="trash" size="sm" /></button
  >
{/if}
