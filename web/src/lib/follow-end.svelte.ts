// Following the end of something being written, in a box that scrolls: a chat's thread, a
// reply's reasoning. The box follows only while the reader leaves it there.
//
// The reader always wins. Whatever they do to scroll (a wheel turned up, a finger moving, the
// scrollbar pressed, a key) lets go at once, before a follow already asked for can pull the
// box back. Scrolling back to the end takes it again. The box's own scrolling is told from the
// reader's by where it left the box: a scroll event elsewhere is the reader's.

/** keys that scroll away from the end */
const KEYS_UP = new Set(['PageUp', 'Home', 'ArrowUp'])

/** how near the end, in pixels, counts as at it */
const AT_END = 2

export class FollowEnd {
  /** the box follows its end as it grows */
  following = true
  /** how far the box is from its end, in pixels */
  fromEnd = $state(0)

  #box: HTMLElement | undefined
  /** where the box last scrolled itself to, to tell its scroll events from the reader's */
  #wrote = -1
  #frame = 0

  /** keys that scroll up let go too: for the chat's thread, which takes them unfocused */
  readonly keys: boolean

  constructor({ keys = false } = {}) {
    this.keys = keys
  }

  /** Attaches to the box that scrolls. */
  attach = (box: HTMLElement) => {
    this.#box = box
    const onwheel = (e: WheelEvent) => {
      if (e.deltaY < 0) this.letGo()
    }
    const ontouchmove = () => this.letGo()
    // a press on the scrollbar, which is beside the box's content
    const onpointerdown = (e: PointerEvent) => {
      if (e.target === box && e.offsetX > box.clientWidth) this.letGo()
    }
    const onkeydown = (e: KeyboardEvent) => {
      if (KEYS_UP.has(e.key) && !isEditable(e.target)) this.letGo()
    }
    const onscroll = () => {
      this.#measure()
      if (Math.abs(box.scrollTop - this.#wrote) < 1) return
      this.#wrote = -1
      this.following = this.fromEnd <= AT_END
    }
    // what the box holds changed size: it was written to, a picture loaded, a row appeared
    const resized = new ResizeObserver(() => this.#settle())
    for (const child of box.children) resized.observe(child)
    box.addEventListener('wheel', onwheel, { passive: true })
    box.addEventListener('touchmove', ontouchmove, { passive: true })
    box.addEventListener('pointerdown', onpointerdown)
    box.addEventListener('scroll', onscroll, { passive: true })
    if (this.keys) window.addEventListener('keydown', onkeydown)
    return () => {
      resized.disconnect()
      cancelAnimationFrame(this.#frame)
      box.removeEventListener('wheel', onwheel)
      box.removeEventListener('touchmove', ontouchmove)
      box.removeEventListener('pointerdown', onpointerdown)
      box.removeEventListener('scroll', onscroll)
      window.removeEventListener('keydown', onkeydown)
      this.#box = undefined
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

  /** To the end if the box follows it; else only how far it is from it. */
  #settle() {
    if (this.following) this.#scroll(Infinity)
    else this.#measure()
  }

  #scroll(top: number) {
    const box = this.#box
    if (!box) return
    box.scrollTop = Math.min(top, box.scrollHeight)
    this.#wrote = box.scrollTop
    this.#measure()
  }

  #measure() {
    const box = this.#box
    if (box) this.fromEnd = Math.max(0, box.scrollHeight - box.scrollTop - box.clientHeight)
  }
}

function isEditable(target: EventTarget | null) {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))
  )
}
