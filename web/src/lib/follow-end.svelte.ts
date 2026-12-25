// Following the end of something being written, in a box that scrolls: a chat's thread, a
// reply's reasoning. The box follows only while the reader leaves it there.
//
// The reader always wins. Whatever they do to scroll (a wheel turned up, a finger moving, the
// scrollbar or the wheel pressed, a key) lets go at once, before a follow already asked for can
// pull the box back; the page's own jumps let go first too (`letGo`). While a finger is on the box,
// it isn't pulled at all: the browser tells of the finger's first moves late, or not at all.
// Nor while the mouse is pressed on it: what is pressed stays under the pointer until it is let up,
// or the press wouldn't be a click. A click that opens something in the box lets go too: the reader
// is to read it, not to see it pulled away.
//
// Scrolling back down to the end takes it again, and only that: the first pixels of a scroll up
// are still at the end. A scroll that is none of these changes nothing: the browser pulls the box
// up by itself when what it holds shrinks under its end, or when the box grows as a phone's
// keyboard closes, and that is the reader neither leaving the end nor going to it.
//
// Given the things the box holds, in order (`anchors`), it keeps the one the reader reads in
// place while what is above it changes size: messages drawn above (thread-window.svelte.ts), a
// picture loaded. The browser's own scroll anchoring is off in such a box, as its moves would look
// like the reader's.

/** keys that scroll away from the end */
const KEYS_UP = new Set(['PageUp', 'Home', 'ArrowUp'])

/** how near the end, in pixels, counts as at it */
const AT_END = 2

/** how long, in ms, where the end was still counts as the end: the browser scrolls to the end as
 * it last drew it, and what is being written may have grown by the time the page hears of it */
const END_WAS = 100

/** how long, in ms, the box still stays where it is once a finger or the mouse is let up: the
 * click comes after that, on what is there by then */
const CLICK_WITHIN = 100

export class FollowEnd {
  /** the box follows its end as it grows */
  following = true
  /** how far the box is from its end, in pixels */
  fromEnd = $state(0)

  #box: HTMLElement | undefined
  /** where the box last scrolled itself to, to tell its scroll events from the others */
  #wrote = -1
  #frame = 0
  /** a finger is on the box, or was just now */
  #touched = false
  /** the mouse is pressed on the box, or was just now */
  #pressed = false
  #letUp: ReturnType<typeof setTimeout> | undefined
  /** where the box was scrolled to at its last scroll */
  #top = 0
  /** how far the box could scroll when last measured, and before that, each until when */
  #end = 0
  #ends: { end: number; until: number }[] = []

  /** the first thing on screen, and how far below the box's top it was */
  #anchor: { at: Element; top: number } | undefined

  /** keys that scroll up let go too: for the chat's thread, which takes them unfocused */
  readonly keys: boolean
  /** whether the box's end is the end of what it shows: the thread's isn't while its newest
   * messages aren't drawn, and it doesn't follow then */
  readonly canFollow: () => boolean
  /** the things the box holds, in order, to keep the one on screen in place */
  readonly anchors: (() => Iterable<Element>) | undefined

  constructor({
    keys = false,
    canFollow = () => true,
    anchors,
  }: { keys?: boolean; canFollow?: () => boolean; anchors?: () => Iterable<Element> } = {}) {
    this.keys = keys
    this.canFollow = canFollow
    this.anchors = anchors
  }

  /** Attaches to the box that scrolls. */
  attach = (box: HTMLElement) => {
    this.#box = box
    const onwheel = (e: WheelEvent) => {
      if (e.deltaY < 0) this.letGo()
    }
    // A finger's events go to what it was put on, even once that is gone from the page, as when
    // the paragraph under it is written anew: they are heard there, not on the box.
    const ontouchstart = (e: TouchEvent) => {
      clearTimeout(this.#letUp)
      this.#touched = true
      const on = e.target
      on?.addEventListener('touchmove', ontouchmove, { passive: true, once: true })
      on?.addEventListener('touchend', ontouchend)
      on?.addEventListener('touchcancel', ontouchend)
    }
    // its first move lets go; from there on, where it scrolls to says (`onscroll`)
    const ontouchmove = () => this.letGo()
    const ontouchend = (event: Event) => {
      const e = event as TouchEvent
      if (!e.targetTouches.length) {
        e.target?.removeEventListener('touchmove', ontouchmove)
        e.target?.removeEventListener('touchend', ontouchend)
        e.target?.removeEventListener('touchcancel', ontouchend)
      }
      if (!e.touches.length) letUp()
    }
    const letUp = () => {
      window.removeEventListener('pointerup', letUp)
      window.removeEventListener('pointercancel', letUp)
      clearTimeout(this.#letUp)
      this.#letUp = setTimeout(() => {
        this.#touched = this.#pressed = false
        // what was written meanwhile
        if (this.following) this.grew()
      }, CLICK_WITHIN)
    }
    // a press on the scrollbar, which is beside the box's content, or of the wheel, to scroll
    // by moving the mouse
    const onpointerdown = (e: PointerEvent) => {
      if ((e.target === box && e.offsetX > box.clientWidth) || e.button === 1) this.letGo()
      // (a finger is heard by its touch events: its pointer is canceled once it scrolls)
      if (e.pointerType === 'touch' || e.button !== 0) return
      clearTimeout(this.#letUp)
      this.#pressed = true
      window.addEventListener('pointerup', letUp)
      window.addEventListener('pointercancel', letUp)
    }
    const onclick = (e: MouseEvent) => {
      const head = e.target instanceof Element ? e.target.closest('summary') : null
      const opened = head?.parentElement
      // (it opens after its click is heard here)
      if (opened instanceof HTMLDetailsElement && !opened.open && !e.defaultPrevented) this.letGo()
    }
    const onkeydown = (e: KeyboardEvent) => {
      if (KEYS_UP.has(e.key) && !isEditable(e.target)) this.letGo()
    }
    const onscroll = () => {
      this.#measure()
      const down = box.scrollTop > this.#top
      const up = box.scrollTop < this.#top
      this.#top = box.scrollTop
      if (Math.abs(box.scrollTop - this.#wrote) < 1) return
      this.#wrote = -1
      // moved up by the finger, not by the browser, which leaves the box at its end
      if (up && this.#touched && this.fromEnd >= 1) this.letGo()
      // scrolled down to the end, or to where it just was: following it again
      const atEnd = this.fromEnd <= AT_END || this.#wasEnd(box.scrollTop)
      if (down && atEnd && this.canFollow()) {
        this.following = true
        if (this.fromEnd > AT_END) this.grew()
      }
      this.#remember()
    }
    // what the box holds changed size: it was written to, a picture loaded, a row appeared
    // and the box itself, as what is under it grows or the window turns
    const resized = new ResizeObserver(() => this.#settle())
    for (const child of box.children) resized.observe(child)
    resized.observe(box)
    box.addEventListener('wheel', onwheel, { passive: true })
    box.addEventListener('touchstart', ontouchstart, { passive: true })
    box.addEventListener('pointerdown', onpointerdown)
    box.addEventListener('click', onclick)
    box.addEventListener('scroll', onscroll, { passive: true })
    if (this.keys) window.addEventListener('keydown', onkeydown)
    return () => {
      resized.disconnect()
      cancelAnimationFrame(this.#frame)
      box.removeEventListener('wheel', onwheel)
      box.removeEventListener('touchstart', ontouchstart)
      box.removeEventListener('pointerdown', onpointerdown)
      box.removeEventListener('click', onclick)
      window.removeEventListener('pointerup', letUp)
      window.removeEventListener('pointercancel', letUp)
      clearTimeout(this.#letUp)
      box.removeEventListener('scroll', onscroll)
      window.removeEventListener('keydown', onkeydown)
      this.#box = undefined
      this.#touched = this.#pressed = false
    }
  }

  /** The box grew: it goes to its end in the next frame, if it still follows by then. */
  grew() {
    if (this.#frame) return
    this.#frame = requestAnimationFrame(() => {
      this.#frame = 0
      this.#settle()
    })
  }

  /** The reader stops following, as by scrolling away. */
  letGo() {
    this.following = false
    cancelAnimationFrame(this.#frame)
    this.#frame = 0
  }

  /** To the end at once, following it from now on: the reader asked, or the box is new. */
  toEnd() {
    this.following = true
    this.#scroll(Infinity)
  }

  /** To `top` at once, without following: the box shows what the reader is to read first. */
  scrollTo(top: number) {
    this.letGo()
    this.#scroll(top)
  }

  /** To the end if the box follows it, once no finger or mouse is on it; else what the reader
   * reads stays in place. */
  #settle() {
    if (this.following && !this.canFollow()) this.letGo()
    if (this.following && (this.#touched || this.#pressed)) this.#measure()
    else if (this.following) this.#scroll(Infinity)
    else this.#keepInPlace()
  }

  /** Notes the first thing on screen, and where. */
  #remember() {
    const box = this.#box
    if (!box || !this.anchors) return
    const top = box.getBoundingClientRect().top
    this.#anchor = undefined
    for (const at of this.anchors()) {
      const place = at.getBoundingClientRect()
      if (place.bottom <= top) continue
      this.#anchor = { at, top: place.top - top }
      return
    }
  }

  /** Scrolls by as much as the thing noted on screen moved, as what is above it changed. It
   * stays noted where the reader left it, so that the box's scrolling by whole pixels doesn't add
   * up from one change to the next. */
  #keepInPlace() {
    const box = this.#box
    const anchor = this.#anchor
    if (!box || !anchor?.at.isConnected) {
      this.#measure()
      this.#remember()
      return
    }
    const moved =
      anchor.at.getBoundingClientRect().top - box.getBoundingClientRect().top - anchor.top
    if (Math.abs(moved) >= 1) this.#scroll(box.scrollTop + moved, { remember: false })
    this.#measure()
  }

  #scroll(top: number, { remember = true } = {}) {
    const box = this.#box
    if (!box) return
    box.scrollTop = Math.min(top, box.scrollHeight)
    this.#wrote = box.scrollTop
    this.#top = box.scrollTop
    this.#measure()
    if (remember) this.#remember()
  }

  #measure() {
    const box = this.#box
    if (!box) return
    const end = box.scrollHeight - box.clientHeight
    if (end !== this.#end) {
      const now = performance.now()
      this.#ends = this.#ends.filter(({ until }) => now - until < END_WAS)
      this.#ends.push({ end: this.#end, until: now })
      this.#end = end
    }
    this.fromEnd = Math.max(0, end - box.scrollTop)
  }

  /** Whether `top` was the box's end a moment ago. */
  #wasEnd(top: number) {
    const now = performance.now()
    return this.#ends.some(
      ({ end, until }) => now - until < END_WAS && Math.abs(top - end) <= AT_END,
    )
  }
}

function isEditable(target: EventTarget | null) {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))
  )
}
