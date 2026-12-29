<script lang="ts" generics="N extends number | null">
  // A number in Settings: what it is called, what it counts, and the field. `read` says what is
  // saved for what is typed (numbers.ts), and `after` what the field shows then.
  import type { Snippet } from 'svelte'

  interface Props {
    /** the field's id on the page */
    id: string
    label: string
    /** what stands beside the label: its unit, or what it is for */
    hint: string
    /** the number as it is saved; none leaves the field empty */
    value: number | null
    /** what is typed, as the number to save; nothing when it isn't to be saved */
    read: (text: string) => N | undefined
    save: (n: N) => void | Promise<void>
    /** What the field shows once a number is typed: that as it was typed, also when the server
     * refuses it, as the card says why; the number it was read as; or, once the save is over, the
     * one that is saved, whatever was typed. */
    after?: 'typed' | 'read' | 'saved'
    /** What the browser's own arrows keep to. The server has the last word on what is saved. */
    min?: number
    max?: number
    step?: number
    /** what an empty field stands for */
    placeholder?: string
    disabled?: boolean
    /** what stands under the field */
    children?: Snippet
  }

  let {
    id,
    label,
    hint,
    value,
    read,
    save,
    after = 'typed',
    min,
    max,
    step,
    placeholder,
    disabled = false,
    children,
  }: Props = $props()

  async function change(input: HTMLInputElement) {
    const n = read(input.value)
    if (n !== undefined) {
      if (after === 'read') input.value = String(n ?? '')
      await save(n)
    }
    if (after === 'saved') input.value = String(value ?? '')
  }
</script>

<div class="field">
  <label for={id}>{label} <small>{hint}</small></label>
  <input
    {id}
    class="input"
    type="number"
    {min}
    {max}
    {step}
    {placeholder}
    value={value ?? ''}
    {disabled}
    onchange={(e) => change(e.currentTarget)}
  />
  {@render children?.()}
</div>
