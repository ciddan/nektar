<script lang="ts">
  // Copies a message's text, and shows a tick for a moment.
  import Icon from './Icon.svelte'

  let { text, title }: { text: string; title: string } = $props()

  let copied = $state(false)
  async function copy() {
    try {
      await navigator.clipboard.writeText(text)
      copied = true
      setTimeout(() => (copied = false), 1300)
    } catch {
      // no clipboard access
    }
  }
</script>

<button class="btn-icon" {title} onclick={copy}><Icon name={copied ? 'check' : 'copy'} size="sm" /></button>
