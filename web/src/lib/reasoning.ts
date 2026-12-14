// How much a chat's model reasons: the levels' names, as the server has them (reasoning.rs), and
// the picker built from what the chosen model can do (its ReasoningCaps, in /v1/models).
import type { Reasoning, ReasoningCaps } from './server-types'

/** Every level, lowest first: `default` sends none, so the model's own; `none` turns it off. */
export const REASONING: readonly Reasoning[] = [
  'default',
  'none',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
  'max',
]

/** `value` when it's a level's name. */
export const reasoningFrom = (value: unknown): Reasoning | undefined =>
  REASONING.find((level) => level === value)

/** What the page calls each level. */
export const LEVEL_NAMES: Record<Reasoning, string> = {
  default: 'Default',
  none: 'Off',
  minimal: 'Minimal',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  xhigh: 'Extra high',
  max: 'Max',
}

const rank = (level: Reasoning) => REASONING.indexOf(level)

/** The common levels a remote API's model is offered, as the server has them. */
const REMOTE_LEVELS: readonly Reasoning[] = ['low', 'medium', 'high']

/** The level a model reasons at when asked for `level`, as the server clamps it (`clamp` in
 * reasoning.rs): a level it hasn't goes to the nearest it has below, else its lowest; Off on a
 * model that can't stop thinking goes to its lowest level; a model with no levels, or that
 * doesn't reason, gets its default. */
export function clampLevel(level: Reasoning, caps: ReasoningCaps): Reasoning {
  const lowest = caps.levels[0]
  if (level === 'default' || caps.kind === 'none' || caps.kind === 'always') return 'default'
  if (caps.kind === 'unknown') {
    if (level === 'none') return caps.off ? 'none' : 'default'
    const refused = REMOTE_LEVELS.includes(level) && !caps.levels.includes(level)
    return refused ? 'default' : level
  }
  if (level === 'none') return caps.off ? 'none' : (lowest ?? 'default')
  if (!caps.levels.length) return level
  const below = caps.levels.filter((l) => rank(l) <= rank(level)).at(-1)
  return below ?? lowest ?? 'default'
}

/** One button of the picker: the level it chooses, and what it says. */
export interface LevelChoice {
  level: Reasoning
  label: string
}

/** What `Default` says: the level the model's default turns out to be, when that is known. */
export const defaultLabel = (caps: ReasoningCaps) =>
  caps.default ? `Default (${LEVEL_NAMES[caps.default]})` : 'Default'

/** The picker's buttons for a model with `caps`, lowest first: Off where thinking turns off, the
 * model's default, and its levels. A model that thinks only on and off has Off and On. None for
 * a model that doesn't reason; a model that always does has nothing to choose either. */
export function levelChoices(caps: ReasoningCaps | undefined): LevelChoice[] {
  if (!caps || caps.kind === 'none' || caps.kind === 'always') return []
  if (caps.kind === 'levels' && !caps.levels.length) {
    return [
      { level: 'none', label: 'Off' },
      { level: 'high', label: 'On' },
    ]
  }
  const off: LevelChoice[] = caps.off ? [{ level: 'none', label: 'Off' }] : []
  const levels = caps.levels.map((level) => ({ level, label: LEVEL_NAMES[level] }))
  return [...off, { level: 'default', label: defaultLabel(caps) }, ...levels]
}

/** The button a chat at `level` shows as chosen: the level as the model's caps clamp it, and on
 * a model that thinks only on and off, Off or On. */
export function chosenChoice(level: Reasoning, caps: ReasoningCaps | undefined): Reasoning {
  if (!caps) return level
  const used = clampLevel(level, caps)
  if (caps.kind === 'levels' && !caps.levels.length) {
    const thinks = used === 'default' ? caps.default !== 'none' : used !== 'none'
    return thinks ? 'high' : 'none'
  }
  return used
}

/** A level in a few words, as the picker's summary says it: "Off", "Default (High)", "Medium". */
export function levelName(level: Reasoning, caps: ReasoningCaps | undefined): string {
  if (caps?.kind === 'always') return 'Always on'
  const chosen = chosenChoice(level, caps)
  const choice = levelChoices(caps).find((c) => c.level === chosen)
  return choice?.label ?? LEVEL_NAMES[chosen]
}

/** What a reply's stats say of its reasoning: the level used, and why it isn't the one the chat
 * asked for; on llama.cpp, where the budget cut the thinking short, or that there was no room
 * left to think. */
export function reasoningSaid(said: {
  level: Reasoning
  asked?: Reasoning
  budget?: number
  skipped?: boolean
}): string {
  const { level, asked, budget, skipped } = said
  const parts = [
    level === 'none'
      ? 'reasoning off'
      : level === 'default'
        ? 'reasoning at the model’s default'
        : `reasoning ${LEVEL_NAMES[level]}`,
  ]
  if (asked && level === 'default') {
    parts.push(`${LEVEL_NAMES[asked]} isn’t taken by this model: sent without a level`)
  } else if (asked) parts.push(`the model has no ${LEVEL_NAMES[asked]}`)
  if (budget != null) parts.push(`thinking cut at ${budget.toLocaleString('en')} tokens`)
  if (skipped) parts.push('no room left in the context to think')
  return parts.join(' · ')
}

/** What a model's row in the Models view says of its reasoning: its levels, or that it thinks
 * on and off, or always. Nothing for a model whose caps aren't known, or that doesn't reason. */
export function levelsSaid(caps: ReasoningCaps | undefined): string | null {
  if (!caps || caps.kind === 'none' || caps.kind === 'unknown') return null
  if (caps.kind === 'always') return 'Always reasons'
  if (!caps.levels.length) return 'Reasons on or off'
  const levels = caps.levels.map((level) => LEVEL_NAMES[level]).join(', ')
  return `Reasons: ${levels}${caps.via === 'budget' ? ' (budgets)' : ''}`
}
