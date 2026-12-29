<script lang="ts">
  // Whether Nektar starts a server as it starts itself.
  interface Props {
    start: boolean
    save: (start: boolean) => unknown
    /** when that is, if not always */
    hint?: string
    disabled?: boolean
  }

  let { start, save, hint, disabled = false }: Props = $props()
</script>

<div class="field">
  <span>Start with Nektar{#if hint}{' '}<small>{hint}</small>{/if}</span>
  <div class="seg">
    <button aria-pressed={start} {disabled} onclick={() => save(true)}>On</button>
    <button aria-pressed={!start} {disabled} onclick={() => save(false)}>Off</button>
  </div>
</div>
