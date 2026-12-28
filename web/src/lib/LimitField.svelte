<script lang="ts">
  // A limit of the page's settings, as a card of Settings shows it: what it is called, what it
  // counts and may be, and its number. What is typed is kept within the limit's bounds, and
  // anything else puts its default back.
  import type { Snippet } from 'svelte'
  import { type Bounds, within } from './limits'
  import { LIMITS, type LimitKey } from './server-types'
  import { settings } from './settings.svelte'

  interface Props {
    /** the field's id on the page */
    id: string
    /** which limit it is */
    limit: LimitKey
    label: string
    /** what stands beside the label: the unit, and how far the limit goes */
    hint: (bounds: Bounds) => string
    /** the limit was changed here */
    onchanged?: () => void
    /** what stands under the field */
    children?: Snippet
  }

  let { id, limit, label, hint, onchanged, children }: Props = $props()

  const bounds = $derived(LIMITS[limit])

  function set(input: HTMLInputElement) {
    settings[limit] = within(input.valueAsNumber, bounds)
    input.value = String(settings[limit])
    onchanged?.()
  }
</script>

<div class="field">
  <label for={id}>{label} <small>{hint(bounds)}</small></label>
  <input
    {id}
    class="input"
    type="number"
    min={bounds.least}
    max={bounds.most}
    value={settings[limit]}
    onchange={(e) => set(e.currentTarget)}
  />
  {@render children?.()}
</div>
