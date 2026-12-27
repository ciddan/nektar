<script lang="ts">
  // AI Toolkit's own page on a rented pod, and the password Nektar chose for it.
  import CopyButton from './CopyButton.svelte'

  let { address, password }: { address: string; password: string } = $props()
</script>

<p class="access">
  <a href={address} target="_blank" rel="noopener noreferrer">AI Toolkit's own page</a> asks for this password:
</p>
<div class="password">
  <code>{password}</code>
  <CopyButton text={password} title="Copy the password" />
</div>

<style>
  .access {
    margin: 0;
    color: var(--ink-muted);
    font-size: 13px;
  }
  .password {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .password code {
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>
