// The clock of the turn the page follows: when it started, when its model began to load and to
// read, when the first token came, and how much it has written since. The top bar and the Monitor
// show it while a reply streams. Times are performance.now()'s, in ms.

export const clock = $state({
  /** when the turn started */
  started: 0,
  /** when the model's load began: after the wait for ComfyUI, if there was one */
  loading: 0,
  /** when the prompt's reading began: the turn's start, or the end of the model's load */
  reading: 0,
  /** when the first token came; 0 before it */
  firstToken: 0,
  /** the pieces of text received: a live estimate of the tokens written */
  tokens: 0,
  /** time since the first token that the model wasn't writing: a tool, a picture, a reload */
  away: 0,
  /** when the present such stretch began; 0 while the model writes */
  awaySince: 0,
})

/** A turn starts: every time is its own, none left from the turn before. */
export function startClock() {
  const now = performance.now()
  clock.started = now
  clock.loading = now
  clock.reading = now
  clock.firstToken = 0
  clock.tokens = 0
  clock.away = 0
  clock.awaySince = 0
}

/** The model's load began. */
export function loadBegan() {
  clock.loading = performance.now()
}

/** The model is loaded: it reads the prompt. */
export function readBegan() {
  clock.reading = performance.now()
}

/** A token came: a stretch away from writing, if there was one, is over. */
export function tokenCame() {
  const now = performance.now()
  clock.firstToken ||= now
  if (clock.awaySince) {
    clock.away += now - clock.awaySince
    clock.awaySince = 0
  }
  clock.tokens++
}

/** The model that was writing does something else now. */
export function leftWriting() {
  if (clock.firstToken && !clock.awaySince) clock.awaySince = performance.now()
}

/** Seconds the model has spent writing since its first token, at `now`: what its live speed is
 * worked out over, not the time it spent on a tool, a picture, or loading again after one. */
export function writingSeconds(now: number): number {
  if (!clock.firstToken) return 0
  const away = clock.away + (clock.awaySince ? now - clock.awaySince : 0)
  return Math.max(0, now - clock.firstToken - away) / 1000
}
