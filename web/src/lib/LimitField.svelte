<script lang="ts">
  // A limit of the page's settings, as a card of Settings shows it: what it is called, what it
  // counts and may be, and its number. What is typed is kept within the limit's bounds, and
  // anything else puts its default back.
  import type { Snippet } from 'svelte'
  import type { Bounds } from './limits'
  import NumberField from './NumberField.svelte'
  import { boundedBy } from './numbers'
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

  function save(n: number) {
    settings[limit] = n
    onchanged?.()
  }
</script>

<NumberField
  {id}
  {label}
  hint={hint(bounds)}
  value={settings[limit]}
  read={boundedBy(bounds)}
  {save}
  after="read"
  min={bounds.least}
  max={bounds.most}
  {children}
/>
