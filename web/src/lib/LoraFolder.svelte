<script lang="ts">
  // A folder among ComfyUI's LoRAs: one of those LoraManager lists, or another typed in.
  let {
    id,
    value = $bindable(),
    folders,
    disabled = false,
    onchange,
  }: {
    id: string
    value: string
    folders: string[]
    disabled?: boolean
    onchange?: (folder: string) => void
  } = $props()
</script>

<input
  {id}
  class="input"
  list="{id}-known"
  autocomplete="off"
  spellcheck="false"
  placeholder="Right in ComfyUI's LoRAs folder"
  {disabled}
  bind:value
  onchange={(e) => onchange?.(e.currentTarget.value.trim())}
/>
<datalist id="{id}-known">
  {#each folders as folder (folder)}<option value={folder}></option>{/each}
</datalist>
