// How many tokens the model had before it as a reply ended, which the top bar shows.

import type { Msg } from './convs.svelte'

/** The prompt of the reply's last round and what that round wrote. The prompt holds what the
 * rounds before it wrote, so `out`, which counts all of them, isn't added to it. `approx`: a
 * guess, or without the last round's own part, as replies saved before it was kept don't say. */
export function tokensAtEnd({ stats, rounds, steps }: Pick<Msg, 'stats' | 'rounds' | 'steps'>) {
  if (!stats) return null
  const { prompt, out, last } = stats
  // stopped or failed before the runner counted: what was written is all that is known
  if (prompt == null) return { tokens: out ?? 0, approx: !!stats.approx }
  if (last != null) return { tokens: prompt + last, approx: false }
  if (rounds?.length || steps?.length) return { tokens: prompt, approx: true }
  return { tokens: prompt + (out ?? 0), approx: !!stats.approx }
}
