<script lang="ts" module>
  /** A choice in a row's menu; one with `items` opens them as a step of their own. */
  export interface MenuItem {
    label: string
    icon: string
    /** said after the label, quieter: a count, "here now" */
    note?: string
    danger?: boolean
    disabled?: boolean
    onselect?: () => void
    items?: MenuItem[]
    /** what the step of `items` says it is for */
    heading?: string
    /** how deep it sits in a list of projects: 0 at the top */
    indent?: number
  }
</script>

<script lang="ts">
  // The menu of a row in the conversation list: a chat's or a project's, from its ⋯ or a right-
  // click. Beside the pointer on a desktop, with a step's items to the side; on a phone, a sheet
  // from the bottom whose step replaces it, with a way back.
  import { tick } from 'svelte'
  import { clickElsewhere } from './click-elsewhere'
  import Icon from './Icon.svelte'
  import Sheet from './Sheet.svelte'
  import { viewport } from './viewport.svelte'

  let {
    items,
    at,
    title,
    subtitle = '',
    onclose,
  }: {
    items: MenuItem[]
    /** where it opens: the pointer, or the corner of the ⋯ it opened from */
    at: { x: number; y: number }
    /** what the sheet is about, on a phone */
    title: string
    subtitle?: string
    onclose: () => void
  } = $props()

  /** the item whose own items are shown */
  let step = $state<MenuItem | null>(null)
  let menu = $state<HTMLDivElement>()
  let side = $state<HTMLDivElement>()
  /** where the menu sits, kept inside the window */
  let place = $state({ x: 0, y: 0 })
  let sidePlace = $state({ x: 0, y: 0 })

  const fit = (x: number, y: number, el: HTMLElement) => ({
    x: Math.max(8, Math.min(x, innerWidth - el.offsetWidth - 8)),
    y: Math.max(8, Math.min(y, innerHeight - el.offsetHeight - 8)),
  })

  $effect(() => {
    if (!menu) return
    place = fit(at.x, at.y, menu)
    void tick().then(() => menu?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus())
  })

  function choose(item: MenuItem, event: MouseEvent) {
    if (item.disabled) return
    if (item.items) {
      step = step === item ? null : item
      if (step && !viewport.narrow) openSide(event.currentTarget as HTMLElement)
      return
    }
    onclose()
    item.onselect?.()
  }

  async function openSide(from: HTMLElement) {
    const box = from.getBoundingClientRect()
    await tick()
    if (!side || !menu) return
    const right = menu.getBoundingClientRect().right + 6
    // to the left when there's no room to the right
    const x = right + side.offsetWidth > innerWidth - 8 ? box.left - side.offsetWidth - 6 : right
    sidePlace = fit(x, box.top - 6, side)
    side.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus()
  }

  /** Escape closes the step first, then the menu; the arrows move between its items. */
  function keys(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      if (step && !viewport.narrow) {
        step = null
        menu?.querySelector<HTMLButtonElement>('[aria-expanded="true"]')?.focus()
      } else onclose()
      return
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    event.preventDefault()
    const list = event.currentTarget as HTMLElement
    const buttons = [...list.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')]
    const focused = buttons.indexOf(document.activeElement as HTMLButtonElement)
    const next = event.key === 'ArrowDown' ? focused + 1 : focused - 1
    buttons[(next + buttons.length) % buttons.length]?.focus()
  }
</script>

{#snippet entries(list: MenuItem[])}
  {#each list as item, index (index)}
    {#if item.danger && index > 0}<div class="rowmenu__sep" role="separator"></div>{/if}
    <button
      role="menuitem"
      class:danger={item.danger}
      disabled={item.disabled}
      aria-haspopup={item.items ? 'menu' : undefined}
      aria-expanded={item.items ? step === item : undefined}
      style:padding-left={item.indent ? `${12 + item.indent * 16}px` : undefined}
      onclick={(event) => choose(item, event)}
      onmouseenter={(event) => {
        // a step opens on hover only when none is: the pointer on its way to one crosses others
        if (!viewport.narrow && item.items && !step) choose(item, event)
      }}
    >
      <Icon name={item.icon} size={viewport.narrow ? '' : 'sm'} />
      <span class="rowmenu__label">{item.label}</span>
      {#if item.note}<small>{item.note}</small>{/if}
      {#if item.items}<span class="rowmenu__more"><Icon name="chev-r" size="xs" /></span>{/if}
    </button>
  {/each}
{/snippet}

{#if viewport.narrow}
  <Sheet label={title} {onclose}>
    <div class="rowmenu--sheet" role="menu" tabindex="-1" aria-label={title} onkeydown={keys}>
      {#if step?.items}
        <div class="rowmenu__head">
          <button class="btn-icon rowmenu__back" aria-label="Back" onclick={() => (step = null)}
            ><Icon name="chev-r" /></button
          >
          <div>
            <b>{step.heading ?? step.label}</b>
            <small>{title}</small>
          </div>
        </div>
        {@render entries(step.items)}
      {:else}
        <div class="rowmenu__head">
          <div>
            <b>{title}</b>
            {#if subtitle}<small>{subtitle}</small>{/if}
          </div>
        </div>
        {@render entries(items)}
      {/if}
    </div>
  </Sheet>
{:else}
  <div class="rowmenu__wrap" use:clickElsewhere={onclose}>
    <div
      class="pop open rowmenu"
      role="menu"
      tabindex="-1"
      aria-label={title}
      style:left="{place.x}px"
      style:top="{place.y}px"
      bind:this={menu}
      onkeydown={keys}
      oncontextmenu={(event) => event.preventDefault()}
    >
      {@render entries(items)}
    </div>
    {#if step?.items}
      <div
        class="pop open rowmenu"
        role="menu"
        tabindex="-1"
        aria-label={step.label}
        style:left="{sidePlace.x}px"
        style:top="{sidePlace.y}px"
        bind:this={side}
        onkeydown={keys}
        oncontextmenu={(event) => event.preventDefault()}
      >
        {#if step.heading}<div class="rowmenu__heading">{step.heading}</div>{/if}
        {@render entries(step.items)}
      </div>
    {/if}
  </div>
{/if}

<style>
  .rowmenu {
    position: fixed;
    right: auto;
    z-index: 45;
    max-width: min(300px, calc(100vw - 16px));
  }
  .rowmenu button.danger {
    color: var(--del);
  }
  .rowmenu button:disabled {
    cursor: default;
    color: var(--ink-muted);
  }
  .rowmenu button:disabled:hover {
    background: transparent;
  }
  .rowmenu__label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rowmenu__more {
    display: inline-flex;
    margin-left: auto;
    color: var(--ink-muted);
  }
  .rowmenu__sep {
    height: 1px;
    margin: 5px 6px;
    background: var(--line);
  }
  .rowmenu__heading {
    max-width: 260px;
    padding: 6px 12px 4px;
    overflow: hidden;
    color: var(--ink-muted);
    font-size: 11.5px;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  /* on a phone: the sheet's rows, a thumb's height */
  .rowmenu--sheet {
    outline: none;
  }
  .rowmenu--sheet button[role='menuitem'] {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 52px;
    padding: 0 12px;
    border: 0;
    border-radius: 11px;
    background: transparent;
    color: var(--ink-soft);
    font-size: 15px;
    text-align: left;
    cursor: pointer;
  }
  .rowmenu--sheet button[role='menuitem']:hover {
    background: var(--surface-2);
    color: var(--ink);
  }
  .rowmenu--sheet button.danger {
    color: var(--del);
  }
  .rowmenu--sheet button:disabled {
    color: var(--ink-muted);
  }
  .rowmenu--sheet small {
    margin-left: auto;
    padding-left: 14px;
    color: var(--ink-muted);
    font-size: 12.5px;
  }
  .rowmenu__head {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 6px;
    padding: 2px 12px 10px;
    border-bottom: 1px solid var(--line);
  }
  .rowmenu__head b,
  .rowmenu__head small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rowmenu__head small {
    margin: 0;
    padding: 0;
    color: var(--ink-muted);
    font-size: 12.5px;
  }
  .rowmenu__head div {
    min-width: 0;
  }
  .rowmenu__back {
    width: 40px;
    height: 40px;
    margin-left: -10px;
    transform: rotate(180deg);
  }
</style>
