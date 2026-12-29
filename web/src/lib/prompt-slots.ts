// Slots in a system prompt, such as {{current_date}}: the server fills each in as a turn starts
// (turns/slots.rs, whose NAMES these are). One of another name is sent as it is written.

export interface PromptSlot {
  name: string
  /** what it becomes, as the editor says when it is pointed at */
  says: string
}

export const PROMPT_SLOTS: PromptSlot[] = [
  { name: 'current_date', says: "Today's date, as Friday, December 18, 2026" },
  { name: 'current_date_iso', says: "Today's date, as 2026-12-18" },
  { name: 'timezone', says: "The server's time zone, as Europe/Stockholm (UTC+01:00)" },
  {
    name: 'workspace',
    says: 'Where code works in the sandbox, /work/scratch; none when running code is off',
  },
  {
    name: 'tools',
    says: 'What the chat can do, as "web search and running code in a sandbox"; none without tools',
  },
  { name: 'model', says: 'The model that answers' },
  { name: 'project', says: 'The project the chat is in, as Work / Research; none outside one' },
  { name: 'chat_title', says: "The chat's title" },
]

/** A slot as it is written in a prompt. */
export const slotText = (name: string) => `{{${name}}}`

/** The names in braces in `text` that aren't slots, each once: they are sent as written. */
export function unknownSlots(text: string): string[] {
  const known = new Set(PROMPT_SLOTS.map((slot) => slot.name))
  const names = [...text.matchAll(/\{\{([^{}]*)\}\}/g)].map(([, name = '']) => name.trim())
  return [...new Set(names.filter((name) => name && !known.has(name)))]
}

/** `text` with slot `name` in place of its characters from `start` to `end`, and where the caret
 * goes after it. */
export function insertSlot(text: string, start: number, end: number, name: string) {
  const slot = slotText(name)
  return { text: text.slice(0, start) + slot + text.slice(end), caret: start + slot.length }
}
