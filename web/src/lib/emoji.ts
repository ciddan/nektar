// The emoji the message box's picker offers (emoji-data.ts, written by scripts/emoji-data.py):
// GitHub's shortcodes for them, as `:smile:`, in Unicode's order. Some have more than one.
import { ranked } from './pickers'

export interface Emoji {
  /** the emoji itself, as it is inserted */
  char: string
  /** its shortcode, without the colons: `smile` */
  code: string
  /** its name in Unicode's words: "grinning face with smiling eyes" */
  name: string
}

/** The emoji from their lines in emoji-data.ts: each the emoji, its shortcode and its name. */
export function parseEmoji(lines: string): Emoji[] {
  return lines
    .split('\n')
    .filter((line) => line.trim())
    .map((line) => {
      const [char = '', code = '', ...name] = line.split(' ')
      return { char, code, name: name.join(' ') }
    })
}

let loaded: Promise<Emoji[]> | undefined

/** The emoji, read once: their data is loaded the first time a `:` asks for it, not with the
 * page. */
export function loadEmoji(): Promise<Emoji[]> {
  loaded ??= import('./emoji-data').then(({ EMOJI_LINES }) => parseEmoji(EMOJI_LINES))
  return loaded
}

/** The emoji whose shortcodes match what is typed after a `:`: those it starts first, then those
 * it is inside, each in Unicode's order. */
export const matchEmoji = (emoji: readonly Emoji[], query: string) =>
  ranked(emoji, query, (e) => [e.code])
