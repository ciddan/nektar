<script lang="ts">
  // A reply's speaker button: reads its text aloud, in Settings → Speech's voice, and stops it.
  // The same button stops a reply read while it's written.
  import Icon from './Icon.svelte'
  import { readAloud, speaking, stopSpeaking } from './speech-player.svelte'

  let { id, text }: { id: string; text: string } = $props()

  const reading = $derived(speaking.message === id)
  const failed = $derived(speaking.errorFor === id ? speaking.error : '')
</script>

<button
  class="btn-icon"
  title={reading ? 'Stop reading aloud' : 'Read aloud'}
  aria-pressed={reading}
  onclick={() => (reading ? stopSpeaking() : void readAloud(id, text))}
  ><Icon name={reading ? 'stop' : 'speaker'} size="sm" /></button
>
{#if failed}<span class="speak-failed" role="status" title={failed}>Couldn't read it aloud</span>{/if}

<style>
  .speak-failed {
    font-size: 12px;
    color: var(--warn-text);
  }
</style>
