// Dragging in the conversation list: a chat onto a project, or out onto the loose chats; a project
// into another, or before or after one, which takes it out of the one it was in. Pointer events, not the browser's drag and drop: the composer takes
// files dragged over the window, and the desktop app's own drop handler stands between the page and
// native drags. A mouse or a pen drags; a finger scrolls, and a long press opens the row's menu.
//
// Where it can land is marked in the page: `data-drop="project:<id>"` or `data-drop="loose"` for a
// chat; for a project, `data-project-row="<id>"` on each project row, whose top quarter puts it
// before that project, its bottom quarter after it, and its middle inside it (and its bottom too,
// with `data-project-open`, when the project shows what's in it under the row), and
// `data-drop-end` below the projects, which puts it last at the top.

/** What is being dragged, and over what. */
export const drag = $state({
  active: false,
  kind: 'chat' as 'chat' | 'project',
  id: '',
  title: '',
  /** where the dragged chat is now: its project's id, or '' when it's loose */
  from: '',
  x: 0,
  y: 0,
  /** where it would land: `project:<id>` or `loose` for a chat; for a project `into:<id>`,
   * `before:<id>`, `after:<id>` or `end` */
  over: null as string | null,
})

/** How far the pointer moves before a press is a drag, in pixels. */
const THRESHOLD = 5
/** How long a folded project is hovered before it opens, in milliseconds. */
const OPEN_AFTER_MS = 600
/** How near the list's edge the pointer scrolls it, in pixels. */
const EDGE = 36

export interface DragSource {
  kind: 'chat' | 'project'
  id: string
  title: string
  from?: string
  /** called on a drop, with where */
  ondrop: (over: string) => void
  /** a project hovered while dragging, that may open */
  onhover?: (project: string) => void
  /** whether it may land there; a place it may not is no target */
  accepts?: (over: string) => boolean
}

/** Where the pointer is over, for what's dragged. */
function overAt(x: number, y: number, kind: 'chat' | 'project'): string | null {
  const element = document.elementFromPoint(x, y)
  if (!element) return null
  if (kind === 'chat') return element.closest<HTMLElement>('[data-drop]')?.dataset.drop ?? null
  if (element.closest('[data-drop-end]')) return 'end'
  const row = element.closest<HTMLElement>('[data-project-row]')
  if (!row) return null
  const id = row.dataset.projectRow
  const box = row.getBoundingClientRect()
  const at = (y - box.top) / box.height
  if (at < 0.25) return `before:${id}`
  if (at > 0.75 && row.dataset.projectOpen === undefined) return `after:${id}`
  return `into:${id}`
}

/** Stops the click that ends a drag, so the row it was let go on doesn't open. */
function swallow(click: MouseEvent) {
  click.stopPropagation()
  click.preventDefault()
}

/** Makes a row draggable. */
export function listDrag(node: HTMLElement, source: DragSource) {
  let current = source
  let start: { x: number; y: number; pointer: number } | null = null
  let hoverTimer: ReturnType<typeof setTimeout> | undefined
  let hovered = ''
  let scroller: HTMLElement | null = null

  const stopHover = () => {
    clearTimeout(hoverTimer)
    hovered = ''
  }

  function end() {
    start = null
    stopHover()
    drag.active = false
    drag.over = null
    window.removeEventListener('pointermove', onmove)
    window.removeEventListener('pointerup', onup)
    window.removeEventListener('pointercancel', end)
    window.removeEventListener('keydown', onkey, true)
  }

  function onmove(event: PointerEvent) {
    if (!start || event.pointerId !== start.pointer) return
    if (!drag.active) {
      if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < THRESHOLD) return
      Object.assign(drag, {
        active: true,
        kind: current.kind,
        id: current.id,
        title: current.title,
        from: current.from ?? '',
      })
      scroller = node.closest<HTMLElement>('.nav__scroll')
    }
    event.preventDefault()
    drag.x = event.clientX
    drag.y = event.clientY
    const over = overAt(event.clientX, event.clientY, current.kind)
    drag.over = over && (current.accepts?.(over) ?? true) ? over : null
    // a folded project, hovered a moment, opens
    const target = drag.over ?? ''
    const project =
      target.startsWith('project:') || target.startsWith('into:')
        ? target.slice(target.indexOf(':') + 1)
        : ''
    if (project !== hovered) {
      stopHover()
      hovered = project
      if (project && current.onhover)
        hoverTimer = setTimeout(() => current.onhover?.(project), OPEN_AFTER_MS)
    }
    // near the list's top or bottom, it scrolls
    if (scroller) {
      const box = scroller.getBoundingClientRect()
      if (event.clientY < box.top + EDGE) scroller.scrollBy(0, -12)
      else if (event.clientY > box.bottom - EDGE) scroller.scrollBy(0, 12)
    }
  }

  function onup(event: PointerEvent) {
    if (!start || event.pointerId !== start.pointer) return
    const over = drag.active ? drag.over : null
    const dragged = drag.active
    end()
    if (!dragged) return
    // the click that ends a drag, which follows at once, doesn't open the row
    window.addEventListener('click', swallow, true)
    setTimeout(() => window.removeEventListener('click', swallow, true), 0)
    if (over) current.ondrop(over)
  }

  function onkey(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !drag.active) return
    event.preventDefault()
    event.stopPropagation()
    end()
  }

  function ondown(event: PointerEvent) {
    if (event.button !== 0 || event.pointerType === 'touch' || !event.isPrimary) return
    // its buttons and fields keep their own clicks
    if (event.target instanceof Element && event.target.closest('button, input')) return
    start = { x: event.clientX, y: event.clientY, pointer: event.pointerId }
    window.addEventListener('pointermove', onmove)
    window.addEventListener('pointerup', onup)
    window.addEventListener('pointercancel', end)
    window.addEventListener('keydown', onkey, true)
  }

  node.addEventListener('pointerdown', ondown)
  return {
    update(next: DragSource) {
      current = next
    },
    destroy() {
      node.removeEventListener('pointerdown', ondown)
      if (start) end()
    },
  }
}
