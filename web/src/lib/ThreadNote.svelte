<script lang="ts">
  // A note from Nektar in the chat, not a message of the user's: something that went on after the
  // reply that asked for it is done, stopped, or didn't work. It says so in a line, links up to the
  // step that asked, and has what there is to see of it (PictureNote, TrainingNote).
  import type { Snippet } from 'svelte'
  import type { Msg } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { goToStep } from './reveal'

  interface Props {
    note: Msg
    /** the reply that asked, where the chat shows it */
    asked?: Msg
    icon: string
    said?: string
    /** what is left of it, or left to do */
    left?: string
    /** why it didn't work, or was stopped */
    why?: string
    children?: Snippet
  }

  let { note, asked, icon, said, left, why, children }: Props = $props()

  function goTo() {
    if (note.about && note.step !== undefined) void goToStep(note.about, note.step)
  }
</script>

<div class="note is-{note.state}" id="msg-{note.id}" role="note">
  <p class="line">
    <Icon name={icon} size="sm" />
    <span>{said}</span>
    {#if asked}
      <button class="go" onclick={goTo}><Icon name="up" size="xs" />Go to it</button>
    {/if}
  </p>
  {#if left}<p>{left}</p>{/if}
  {#if why}<p class="why">{why}</p>{/if}
  {@render children?.()}
</div>

<style>
  .note {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 2px 0 2px 12px;
    border-left: 2px solid var(--accent);
    font-size: 13px;
    color: var(--ink-muted);
  }
  .note.is-err {
    border-left-color: var(--del);
  }
  .note.is-stopped {
    border-left-color: var(--line);
  }
  .note > :global(p) {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .go {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 3px;
    padding: 0;
    border: none;
    background: none;
    color: var(--accent-text);
    font: inherit;
    cursor: pointer;
  }
  .go:hover {
    text-decoration: underline;
  }
  .is-err .why {
    color: var(--del);
  }
</style>
