// The hummingbird that lives on top of the message box: he sits, now and then swings his legs
// or looks around, reads while a prompt is read, leans while the model thinks, hovers while it
// writes, cheers when it is done and falls asleep when nobody is around. Click him for a trick,
// double-click to make him dance, drag him and he flies back.
//
// Ported from colibri's page (Apache-2.0). He is drawn on a canvas and moved with CSS
// transforms, one animation frame at a time, outside Svelte's reactivity.
import type { Phase } from '../turn-state.svelte'
import { drawPose } from './draw'
import { POSES, type Pose } from './poses'

const SCALE = 3
/** his box, in px: 20 pixels a side */
export const SIZE = 20 * SCALE

/** poses drawn a little lower (sitting) or higher (hovering) than standing, in px */
const POSE_OFFSET: Partial<Record<Pose, number>> = { sit: 13, sit2: 13, fly1: -2, fly2: -2 }
/** how far from the right end of the message box he sits */
const HOME_MARGIN = 30
const BLINK_EVERY_MS = 4200
const BLINK_MS = 130
const SLEEP_AFTER_MS = 90_000
/** how far the pointer moves before a press becomes a drag, in px */
const DRAG_START = 6
const DOUBLE_CLICK_MS = 230

export type Action =
  | 'flap'
  | 'jump'
  | 'cheer'
  | 'dance'
  | 'skate'
  | 'fly'
  | 'look'
  | 'swing'
  | 'sit'
  | 'lean'
  | 'read'
  | 'tap'
  | 'walk'
  | 'hide'
  | 'sleep'

/** what he is up to: an idle moment, a trick, work for a reply, sleep, being dragged */
type Mode = 'idle' | 'busy' | 'work' | 'sleep' | 'drag'

/** thrown into an action that a newer one replaced */
class Replaced extends Error {}

/** tricks he does without getting up */
const SITTING_ACTIONS: Action[] = ['look', 'swing']

const pick = <T>(list: T[]): T => list[Math.floor(Math.random() * list.length)]!
const BUSY_PHASES: Phase[] = [
  'waiting',
  'loading',
  'reading',
  'retrying',
  'thinking',
  'writing',
  'calling',
  'searching',
  'locating',
  'running',
  'cloning',
  'installing',
  'downloading',
  'summarizing',
]

export class Mascot {
  // his place: x along the box from its left end; y down from sitting on it (positive hides him
  // behind it); lift up while he flies
  private x = 0
  private y = 0
  private lift = 0
  private facingRight = false
  /** cut off below the box's top edge, while he hides behind it */
  private clipped = false
  private mode: Mode = 'idle'
  /** bumped by each new action: an older one notices and stops */
  private token = 0
  private animation = { poses: ['sit'] as Pose[], fps: 1, start: 0 }
  private blinkAt = 0
  private drawnFrame = ''
  private nextIdleTrickAt = 0
  private lastInputAt = performance.now()
  private readonly frames = new Map<string, HTMLCanvasElement>()
  private readonly ctx: CanvasRenderingContext2D
  /** the reader asked for less motion: no tricks of his own */
  private readonly calm = matchMedia('(prefers-reduced-motion: reduce)').matches

  constructor(
    private readonly el: HTMLElement,
    private readonly canvas: HTMLCanvasElement,
    private readonly bubble: HTMLElement,
  ) {
    this.ctx = canvas.getContext('2d')!
    for (const pose of Object.keys(POSES) as Pose[]) {
      const noGround = pose.startsWith('sit') // he sits on the box, not on the drawn ground
      this.frames.set(pose, drawPose(pose, SCALE, { noGround }))
      this.frames.set(pose + '*', drawPose(pose, SCALE, { noGround, blink: true }))
    }
  }

  /** Starts drawing and listening; returns the function that stops it all. */
  start(): () => void {
    this.x = this.home()
    this.idle()

    let frame = 0
    const loop = (now: number) => {
      this.render(now)
      frame = requestAnimationFrame(loop)
    }
    frame = requestAnimationFrame(loop)
    const idleTimer = setInterval(() => this.idleTick(), 1000)
    const wake = () => this.wake()
    const resized = new ResizeObserver(() => {
      this.x = this.mode === 'idle' ? this.home() : this.clampX(this.x)
    })
    resized.observe(this.container)
    addEventListener('pointermove', wake, { passive: true })
    addEventListener('keydown', wake)
    const unbindPointer = this.bindPointer()

    return () => {
      this.token++ // stops the running action
      cancelAnimationFrame(frame)
      clearInterval(idleTimer)
      resized.disconnect()
      removeEventListener('pointermove', wake)
      removeEventListener('keydown', wake)
      unbindPointer()
    }
  }

  // ---------------------------------------------------------------- what the page tells him

  /** A trick, e.g. a flap when a model is chosen. */
  act(action: Action) {
    const mode = action === 'sleep' ? 'sleep' : 'busy'
    this.run((t) => this.actions[action](t), mode, !SITTING_ACTIONS.includes(action))
  }

  /** The reply's phase changed: he shows what the model is doing, and how it ended. */
  onPhase(phase: Phase, previous: Phase) {
    if (
      phase === 'waiting' ||
      phase === 'loading' ||
      phase === 'reading' ||
      phase === 'retrying' ||
      phase === 'searching' ||
      phase === 'locating' ||
      phase === 'running' ||
      phase === 'cloning' ||
      phase === 'installing' ||
      phase === 'downloading' ||
      phase === 'summarizing'
    )
      this.work(['read'])
    else if (phase === 'thinking') this.work(['lean'])
    else if (phase === 'writing' || phase === 'calling') {
      const t = this.work(['fly1', 'fly2'], 14)
      this.tween(300, (k) => (this.lift = -8 * k), t).catch(() => {})
    } else if (!BUSY_PHASES.includes(previous)) return
    else if (phase === 'idle') this.act('cheer')
    else if (phase === 'stopped') this.run(async (t) => this.pose(['lie'], 1800, t))
    else if (phase === 'error')
      this.run(async (t) => {
        this.say('Something went wrong: see the message.')
        await this.pose(['lie'], 2600, t)
      })
  }

  /** A speech bubble over him for a moment. */
  say(text: string, ms = 2600) {
    this.bubble.textContent = text
    this.bubble.classList.add('show')
    clearTimeout(this.sayTimer)
    this.sayTimer = setTimeout(() => this.bubble.classList.remove('show'), ms)
  }
  private sayTimer: ReturnType<typeof setTimeout> | undefined

  // ---------------------------------------------------------------- place and drawing

  private get container(): HTMLElement {
    return this.el.parentElement!
  }

  /** where he sits: near the right end of the message box */
  private home() {
    return this.container.clientWidth - SIZE - HOME_MARGIN
  }

  private clampX(x: number) {
    return Math.max(0, Math.min(this.container.clientWidth - SIZE, x))
  }

  private currentPose(now: number): Pose {
    const { poses, fps, start } = this.animation
    const i = Math.max(0, Math.floor(((now - start) / 1000) * fps)) % poses.length
    return poses[i]!
  }

  private render(now: number) {
    const pose = this.currentPose(now)
    if (now > this.blinkAt + BLINK_EVERY_MS) this.blinkAt = now
    const blink = now - this.blinkAt < BLINK_MS && this.mode !== 'sleep'
    const frame = pose + (blink ? '*' : '')
    if (frame !== this.drawnFrame) {
      this.ctx.clearRect(0, 0, SIZE, SIZE)
      this.ctx.drawImage(this.frames.get(frame)!, 0, 0)
      this.drawnFrame = frame
    }
    if (this.mode !== 'drag') {
      const hover = pose === 'fly1' || pose === 'fly2' ? Math.sin(now / 170) * 1.5 : 0
      const top = (POSE_OFFSET[pose] ?? 0) + this.y + this.lift + hover
      this.el.style.transform = `translate(${this.x}px, ${top}px)`
      this.el.style.clipPath = this.clipped ? `inset(0 0 ${Math.max(0, this.y)}px 0)` : 'none'
    }
    this.canvas.style.transform = this.facingRight ? 'scaleX(-1)' : 'none'
  }

  // ---------------------------------------------------------------- the action runner

  private animate(poses: Pose[], fps = 6) {
    this.animation = { poses, fps, start: performance.now() }
  }

  /** Starts something new: whatever ran before stops at its next step. */
  private begin(mode: Mode): number {
    this.token++
    this.mode = mode
    this.lift = 0
    this.y = 0
    this.clipped = false
    return this.token
  }

  private alive(t: number) {
    if (t !== this.token) throw new Replaced()
  }

  private async wait(ms: number, t: number) {
    await new Promise((resolve) => setTimeout(resolve, ms))
    this.alive(t)
  }

  /** Calls `step` with 0 to 1 over `ms`, once a frame. */
  private tween(ms: number, step: (k: number) => void, t: number): Promise<void> {
    return new Promise((resolve, reject) => {
      const start = performance.now()
      const frame = (now: number) => {
        if (t !== this.token) return reject(new Replaced())
        const k = Math.min(1, Math.max(0, (now - start) / ms))
        step(k)
        if (k < 1) requestAnimationFrame(frame)
        else resolve()
      }
      frame(start)
    })
  }

  private async pose(poses: Pose[], ms: number, t: number, fps = 6) {
    this.animate(poses, fps)
    await this.wait(ms, t)
  }

  private async moveTo(
    x: number,
    speed: number,
    t: number,
    poses: Pose[] = ['walk1', 'walk2'],
    fps = 7,
  ) {
    const from = this.x
    const distance = this.clampX(x) - from
    if (Math.abs(distance) < 3) return
    this.facingRight = distance > 0
    this.animate(poses, fps)
    await this.tween((Math.abs(distance) / speed) * 1000, (k) => (this.x = from + distance * k), t)
  }

  private async hop(height: number, ms: number, t: number) {
    await this.tween(ms, (k) => (this.y = -Math.sin(k * Math.PI) * height), t)
    this.y = 0
  }

  /** Back to sitting, with the next idle trick some 20 to 40 s away. */
  private idle() {
    this.begin('idle')
    this.facingRight = false
    this.animate(['sit'])
    this.nextIdleTrickAt = performance.now() + 20_000 + Math.random() * 20_000
  }

  /** Runs an action to its end, then sits again; a newer action ends it early. From sitting
   * he stands up first, unless the action is done sitting. */
  private async run(action: (t: number) => Promise<void>, mode: Mode = 'busy', standUp = true) {
    const wasSitting = this.mode === 'idle'
    const t = this.begin(mode)
    try {
      if (wasSitting && standUp && mode === 'busy') await this.pose(['crouch'], 90, t)
      await action(t)
      if (t === this.token) this.idle()
    } catch (e) {
      if (!(e instanceof Replaced)) throw e
    }
  }

  /** Work for a reply: a pose held until the next phase. Returns the work's token. */
  private work(poses: Pose[], fps = 6): number {
    if (this.mode !== 'work') this.begin('work')
    this.lift = 0
    this.animate(poses, fps)
    return this.token
  }

  private readonly actions: Record<Action, (t: number) => Promise<void>> = {
    flap: (t) => this.pose(['flap1', 'stand'], 1200, t, 5),
    jump: async (t) => {
      await this.pose(['crouch'], 110, t)
      this.animate(['flap1'])
      await this.hop(18, 340, t)
      await this.pose(['crouch'], 90, t)
    },
    cheer: async (t) => {
      this.animate(['flap1', 'flap2'], 8)
      await this.hop(10, 280, t)
      await this.hop(7, 240, t)
    },
    dance: async (t) => {
      const steps: Pose[] = ['dance1', 'flap2', 'dance2', 'flap1']
      for (let i = 0; i < 8; i++) {
        this.animate([steps[i % 4]!])
        this.facingRight = i % 2 === 1
        await this.hop(i % 4 === 3 ? 8 : 4, 280, t)
      }
      this.facingRight = false
    },
    skate: async (t) => {
      const from = this.x
      await this.moveTo(Math.max(0, from - 160), 220, t, ['skate'], 1)
      await this.wait(200, t)
      await this.moveTo(from, 220, t, ['skate'], 1)
      this.facingRight = false
    },
    fly: async (t) => {
      this.animate(['fly1', 'fly2'], 14)
      await this.tween(300, (k) => (this.lift = -14 * k), t)
      await this.wait(1200, t)
      await this.tween(260, (k) => (this.lift = -14 * (1 - k)), t)
    },
    look: async (t) => {
      this.animate(['sit'])
      this.facingRight = true
      await this.wait(900, t)
      this.facingRight = false
      await this.wait(300, t)
    },
    swing: (t) => this.pose(['sit', 'sit2'], 2400, t, 3),
    sit: (t) => this.pose(['sit'], 4000, t),
    lean: (t) => this.pose(['lean'], 3000, t),
    read: (t) => this.pose(['read'], 3000, t),
    tap: (t) => this.pose(['stand', 'tap'], 1600, t, 4),
    walk: async (t) => {
      await this.moveTo(this.x - 80, 60, t)
      await this.wait(400, t)
      await this.moveTo(this.home(), 90, t)
      this.facingRight = false
    },
    hide: async (t) => {
      this.clipped = true
      this.animate(['stand'])
      await this.tween(300, (k) => (this.y = k * SIZE), t) // ducks behind the box
      await this.wait(900, t)
      await this.tween(260, (k) => (this.y = SIZE - k * SIZE * 0.45), t) // peeks out
      await this.wait(800, t)
      await this.tween(220, (k) => (this.y = SIZE * 0.55 * (1 - k)), t)
      this.clipped = false
    },
    sleep: async (t) => {
      this.mode = 'sleep'
      this.bubble.classList.remove('show')
      this.animate(['lie'])
      for (;;) {
        this.snore()
        await this.wait(1800, t)
      }
    },
  }

  /** a "z" that floats up from him and fades */
  private snore() {
    const z = document.createElement('span')
    z.className = 'zz'
    z.textContent = 'z'
    z.style.left = `${this.x + SIZE - 14}px`
    z.style.bottom = `${SIZE * 0.55}px`
    this.container.appendChild(z)
    setTimeout(() => z.remove(), 2500)
  }

  // ---------------------------------------------------------------- on his own

  /** Once a second: asleep after a long quiet, else now and then a small idle trick. */
  private idleTick() {
    if (this.calm || this.mode !== 'idle') return
    const now = performance.now()
    if (now - this.lastInputAt > SLEEP_AFTER_MS) this.act('sleep')
    else if (now > this.nextIdleTrickAt) this.act(pick<Action>(['swing', 'swing', 'look', 'flap']))
  }

  private wake() {
    this.lastInputAt = performance.now()
    if (this.mode === 'sleep') this.act('jump')
  }

  // ---------------------------------------------------------------- clicks and dragging

  private bindPointer(): () => void {
    let press: { x: number; y: number; offsetX: number; offsetY: number } | null = null
    let dropAt = { x: 0, y: 0 }
    let clickTimer: ReturnType<typeof setTimeout> | null = null

    const down = (e: PointerEvent) => {
      e.preventDefault()
      const box = this.el.getBoundingClientRect()
      press = {
        x: e.clientX,
        y: e.clientY,
        offsetX: e.clientX - box.left,
        offsetY: e.clientY - box.top,
      }
      this.el.setPointerCapture(e.pointerId)
    }

    const move = (e: PointerEvent) => {
      if (!press) return
      if (
        this.mode !== 'drag' &&
        Math.hypot(e.clientX - press.x, e.clientY - press.y) > DRAG_START
      ) {
        this.begin('drag')
        this.el.classList.add('dragging')
        this.animate(['fly1', 'fly2'], 14)
      }
      if (this.mode !== 'drag') return
      // he hangs from the pointer where it took him, in the box's coordinates
      const area = this.container.getBoundingClientRect()
      dropAt = {
        x: e.clientX - area.left - press.offsetX,
        y: e.clientY - area.top - press.offsetY + SIZE - 1,
      }
      this.el.style.transform = `translate(${dropAt.x}px, ${dropAt.y}px)`
      this.el.style.clipPath = 'none'
      if (e.movementX) this.facingRight = e.movementX > 0
    }

    const up = () => {
      if (this.mode === 'drag') {
        press = null
        this.el.classList.remove('dragging')
        this.flyHome(dropAt.x, dropAt.y)
        return
      }
      if (!press) return
      press = null
      if (clickTimer) {
        clearTimeout(clickTimer)
        clickTimer = null
        this.act('dance')
        return
      }
      clickTimer = setTimeout(() => {
        clickTimer = null
        this.act(pick<Action>(['flap', 'jump', 'cheer', 'skate', 'fly', 'hide']))
      }, DOUBLE_CLICK_MS)
    }

    this.el.addEventListener('pointerdown', down)
    this.el.addEventListener('pointermove', move)
    this.el.addEventListener('pointerup', up)
    return () => {
      this.el.removeEventListener('pointerdown', down)
      this.el.removeEventListener('pointermove', move)
      this.el.removeEventListener('pointerup', up)
      if (clickTimer) clearTimeout(clickTimer)
    }
  }

  /** Let go somewhere: he flies back to his seat, slowing as he lands. */
  private flyHome(fromX: number, fromY: number) {
    this.run(async (t) => {
      this.x = fromX
      this.y = fromY
      this.animate(['fly1', 'fly2'], 14)
      const toX = this.home()
      this.facingRight = toX > fromX
      await this.tween(
        650,
        (k) => {
          const eased = 1 - Math.pow(1 - k, 3)
          this.x = fromX + (toX - fromX) * eased
          this.y = fromY * (1 - eased)
        },
        t,
      )
      this.y = 0
      this.facingRight = false
      await this.pose(['crouch'], 120, t)
    })
  }
}

// ---------------------------------------------------------------- the one on the page

let current: Mascot | null = null

/** The mascot on the page, set while it is shown. */
export function setMascot(mascot: Mascot | null) {
  current = mascot
}

/** A trick, if he is on the page. */
export function mascotAct(action: Action) {
  current?.act(action)
}
