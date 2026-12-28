// Which of the page's settings the server doesn't have yet, and what a copy read from the server
// may change here (settings-sync.svelte.ts).
//
// The settings are one value on the server, shared by every page and device. A page sends only
// the keys it changed, so that it doesn't put back, from the copy it read when it opened, what
// another page changed since. A write may be replaced by a newer one before it is sent, or fail
// and be tried again: a key stays unsent until a write that held it has gone through. And a copy
// read from the server never takes the place of a change made here that it may be older than.

/** Two values of a setting hold the same: a list is a new one in each snapshot. */
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/** What one write sends: the unsent keys with their values, and when it took them. */
export interface Unsent<S> {
  values: Partial<S>
  at: number
}

export class SettingsSync<S extends object> {
  /** the settings as last seen here: a change is told against them */
  #seen: S
  /** how many times the settings changed here */
  #changes = 0
  /** at which of those times each key last changed */
  #changedAt = new Map<keyof S, number>()
  /** the keys changed here that no write has saved yet */
  #unsent = new Set<keyof S>()

  constructor(seen: S) {
    this.#seen = seen
  }

  /** Takes `current` for the settings as they are now, and answers the keys that changed since
   * they were last seen: those are unsent from now on. */
  changed(current: S): (keyof S)[] {
    const keys = (Object.keys(current) as (keyof S)[]).filter(
      (key) => !same(current[key], this.#seen[key]),
    )
    this.#seen = current
    if (keys.length) this.#changes++
    for (const key of keys) {
      this.#changedAt.set(key, this.#changes)
      this.#unsent.add(key)
    }
    return keys
  }

  /** Whether a change made here is still to be saved. */
  get pending(): boolean {
    return this.#unsent.size > 0
  }

  /** What a write sends now: every unsent key, with its value as last seen; null when there is
   * none. Given to `saved` once the server has it. */
  unsent(): Unsent<S> | null {
    if (!this.#unsent.size) return null
    const values: Partial<S> = {}
    for (const key of this.#unsent) values[key] = this.#seen[key]
    return { values, at: this.#changes }
  }

  /** The server has `sent`: its keys are saved, but for those changed again since it was taken. */
  saved(sent: Unsent<S>) {
    for (const key of Object.keys(sent.values) as (keyof S)[]) {
      if ((this.#changedAt.get(key) ?? 0) <= sent.at) this.#unsent.delete(key)
    }
  }

  /** Now, for a read of the server's copy that is about to begin: `loaded` is told it. */
  get mark(): number {
    return this.#changes
  }

  /**
   * `stored` is the server's copy, read since `mark`. Answers the values to take from it here:
   * those that differ from the page's. A key with a change that is unsent, or made since the
   * read began, keeps the page's value, which the read may be older than. What is taken counts as
   * seen, so taking it is not a change to send back.
   */
  loaded(stored: Partial<S>, mark: number): Partial<S> {
    const seen = { ...this.#seen }
    const taken: Partial<S> = {}
    for (const key of Object.keys(stored) as (keyof S)[]) {
      const value = stored[key] as S[keyof S]
      if (this.#unsent.has(key) || (this.#changedAt.get(key) ?? 0) > mark) continue
      if (same(value, seen[key])) continue
      seen[key] = value
      taken[key] = value
    }
    this.#seen = seen
    return taken
  }
}
