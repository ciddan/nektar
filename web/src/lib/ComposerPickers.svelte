<script lang="ts">
  // The message box's pickers, opened by what is typed at the caret (pickers.ts says when):
  // `:sm` lists the emoji whose shortcodes match, and choosing one puts it in place of `:sm`;
  // `/we` lists the skills and + menu items whose shortcuts or names match, and choosing one
  // removes `/we` and chooses it, as the + menu does. Up and Down move through the list, Enter
  // or Tab chooses, Escape closes it; a click chooses too. The box hands its keys to `keydown`
  // first.
  import { caretOffset } from './caret'
  import { loadEmoji, matchEmoji, type Emoji } from './emoji'
  import Icon from './Icon.svelte'
  import Picker from './Picker.svelte'
  import { replaceTrigger, triggerAt, type Trigger } from './pickers'
  import { choices, matchChoices, type Choice } from './shortcuts.svelte'

  let {
    box,
    text,
    chosen,
    onchoose,
  }: {
    /** the message box */
    box: HTMLTextAreaElement | undefined
    /** what is written in it */
    text: string
    /** whether a skill or + menu item is chosen now: a check beside it says so */
    chosen: (target: string) => boolean
    /** a skill or + menu item was chosen, as clicking it in the + menu would */
    onchoose: (target: string) => void
  } = $props()

  const id = 'composer-picker'

  /** where the caret is in the box, and whether the box has the focus */
  let caret = $state(0)
  let focused = $state(false)

  $effect(() => {
    if (!box) return
    const area = box
    const moved = () => (caret = area.selectionStart)
    const focus = () => {
      focused = true
      moved()
    }
    const blur = () => (focused = false)
    const events = ['input', 'click', 'keyup', 'select'] as const
    for (const event of events) area.addEventListener(event, moved)
    area.addEventListener('focus', focus)
    area.addEventListener('blur', blur)
    focused = document.activeElement === area
    return () => {
      for (const event of events) area.removeEventListener(event, moved)
      area.removeEventListener('focus', focus)
      area.removeEventListener('blur', blur)
    }
  })

  /** the `:` or `/` and the word the caret is at, and which picker it opens */
  const at = $derived.by((): { trigger: Trigger; kind: 'emoji' | 'choice' } | null => {
    if (!focused) return null
    const emoji = triggerAt(text, caret, ':')
    if (emoji) return { trigger: emoji, kind: 'emoji' }
    const choice = triggerAt(text, caret, '/')
    return choice ? { trigger: choice, kind: 'choice' } : null
  })

  /** the emoji, once a `:` has asked for them */
  let emoji: Emoji[] = $state([])
  $effect(() => {
    if (at?.kind === 'emoji' && !emoji.length) void loadEmoji().then((all) => (emoji = all))
  })

  const emojiMatches = $derived(at?.kind === 'emoji' ? matchEmoji(emoji, at.trigger.query) : [])
  const choiceMatches = $derived(at?.kind === 'choice' ? matchChoices(choices(), at.trigger.query) : [])
  const count = $derived(emojiMatches.length + choiceMatches.length)

  /** where the `:` or `/` was when Escape closed its list: it stays closed for that word */
  let closedAt: number | null = $state(null)
  const open = $derived(!!at && count > 0 && closedAt !== at.trigger.start)
  $effect(() => {
    if (closedAt !== null && at?.trigger.start !== closedAt) closedAt = null
  })

  /** the highlighted row: the first, again, whenever what is typed changes */
  let active = $derived.by(() => {
    void at?.trigger.query
    return 0
  })

  /** where the list opens, in the box's frame: at the `:` or `/`, above its line. On the first
   * line, that is above the frame; on a later one, it covers the lines above. */
  const place = $derived.by(() => {
    if (!open || !at || !box) return { left: 0, bottom: 0 }
    const frame = box.offsetParent as HTMLElement | null
    const width = frame?.clientWidth ?? 0
    const offset = caretOffset(box, at.trigger.start)
    const firstLine = offset.top < parseFloat(getComputedStyle(box).lineHeight)
    const top = firstLine ? 0 : box.offsetTop + offset.top
    const left = box.offsetLeft + offset.left
    return {
      left: Math.max(0, Math.min(left, width - Math.min(340, width))),
      bottom: (frame?.clientHeight ?? 0) - top + 8,
    }
  })

  // a screen reader hears the highlighted row as the caret's
  $effect(() => {
    if (!box) return
    if (open) {
      box.setAttribute('aria-controls', id)
      box.setAttribute('aria-activedescendant', `${id}-${active}`)
    } else {
      box.removeAttribute('aria-controls')
      box.removeAttribute('aria-activedescendant')
    }
  })

  /** Puts `insert` in place of the `:` or `/` and its word, the caret after it. */
  function replace(insert: string) {
    if (!box || !at) return
    const replaced = replaceTrigger(box.value, at.trigger, insert)
    box.value = replaced.text
    box.setSelectionRange(replaced.caret, replaced.caret)
    // for the draft, bound to the box's value, and the caret here
    box.dispatchEvent(new Event('input', { bubbles: true }))
  }

  function pickEmoji(e: Emoji) {
    replace(e.char)
  }

  function pickChoice(c: Choice) {
    replace('')
    onchoose(c.target)
  }

  function pickActive() {
    if (at?.kind === 'emoji') pickEmoji(emojiMatches[active]!)
    else pickChoice(choiceMatches[active]!)
  }

  /** The box's keys, while a list is open: true when one was the list's. */
  export function keydown(e: KeyboardEvent): boolean {
    if (!open || !at || e.isComposing) return false
    if (e.key === 'ArrowDown') active = (active + 1) % count
    else if (e.key === 'ArrowUp') active = (active - 1 + count) % count
    else if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') pickActive()
    else if (e.key === 'Escape') closedAt = at.trigger.start
    else return false
    e.preventDefault()
    return true
  }
</script>

{#if open && at?.kind === 'emoji'}
  <Picker
    {id}
    label="Emoji"
    items={emojiMatches}
    key={(e) => e.code}
    {active}
    onhover={(i) => (active = i)}
    left={place.left}
    bottom={place.bottom}
    onpick={pickEmoji}
  >
    {#snippet row(e)}
      <span class="emoji" title={e.name}>{e.char}</span>
      <span class="code">:{e.code}:</span>
    {/snippet}
  </Picker>
{:else if open}
  <Picker
    {id}
    label="Skills and options"
    items={choiceMatches}
    key={(c) => c.target}
    {active}
    onhover={(i) => (active = i)}
    left={place.left}
    bottom={place.bottom}
    onpick={pickChoice}
  >
    {#snippet row(c)}
      <Icon name={c.icon} size="sm" />
      <span class="name">{c.name}</span>
      <span class="end">
        {#if c.alias}<small>/{c.alias}</small>{/if}
        {#if chosen(c.target)}<Icon name="check" size="sm" />{/if}
      </span>
    {/snippet}
  </Picker>
{/if}

<style>
  .emoji {
    width: 22px;
    font-size: 18px;
    line-height: 1;
    text-align: center;
  }
  .code,
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* the shortcut, and a check when it is chosen */
  .end {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
    padding-left: 12px;
    color: var(--ink-muted);
    font-size: 12px;
  }
</style>
