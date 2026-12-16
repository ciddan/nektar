// A model's name cut to what tells it apart in the top bar's chip: its family and size,
// "Gemma 4 26B" for Gemma-4-26B-A4B-it-Q4_K_M. The chip's title and the model menu keep the
// whole name.

/** A size: 26b, 0.6b, 350m, or Gemma 3n's e4b */
const SIZE = /^e?\d+(\.\d+)?[bm]$/i
/** words before the size that say nothing of the family */
const NOISE = /^(latest|it|instruct|chat|gguf|hf)$/i
/** at most this many words of the family before the size */
const FAMILY_WORDS = 2

const capital = (word: string) => word[0]!.toUpperCase() + word.slice(1)

export function shortModelName(name: string): string {
  // an organization's name before a slash is not the model's
  const bare = name.slice(name.lastIndexOf('/') + 1).replace(/\.gguf$/i, '')
  const words = bare.split(/[-:_\s]+/).filter(Boolean)
  const at = words.findIndex((word) => SIZE.test(word))
  // no size to go by (gpt-4o, a remote API's name): the whole name, which the chip cuts if long
  if (at <= 0) return bare
  const family = words
    .slice(0, at)
    .filter((word) => !NOISE.test(word))
    .slice(0, FAMILY_WORDS)
  return [...family.map(capital), words[at]!.toUpperCase()].join(' ')
}
