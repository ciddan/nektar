// A conversation saved as a file: Markdown to read, JSON to keep or process.
import type { Conv } from './convs.svelte'
import { findPrompt, promptName } from './prompts.svelte'

/** A file name from the conversation's title: lower case, words joined by dashes. */
function fileName(conv: Conv, ext: string): string {
  const slug = conv.title
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 60)
  return `${slug || 'conversation'}.${ext}`
}

function download(name: string, text: string, type: string) {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob([text], { type }))
  link.download = name
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 2000)
}

export function exportMarkdown(conv: Conv) {
  const turns = conv.messages.map((m) => {
    const who = m.role === 'user' ? 'You' : 'Nektar'
    const docs = m.docs?.length
      ? m.docs.map((d) => `_Attached: ${d.name}_`).join('\n') + '\n\n'
      : ''
    return `**${who}**\n\n${docs}${m.content}`
  })
  download(
    fileName(conv, 'md'),
    `# ${conv.title}\n\n${turns.join('\n\n---\n\n')}\n`,
    'text/markdown',
  )
}

export function exportJson(conv: Conv, model: string | null) {
  const messages = conv.messages.map((m) => ({
    role: m.role,
    content: m.content,
    ...(m.reasoning ? { reasoning: m.reasoning } : {}),
    ...(m.docs?.length ? { documents: m.docs.map((d) => d.name) } : {}),
  }))
  const prompt = findPrompt(conv.promptId)
  const body = {
    title: conv.title,
    model,
    systemPrompt: prompt ? { name: promptName(prompt), text: prompt.text } : null,
    exported: new Date().toISOString(),
    messages,
  }
  download(fileName(conv, 'json'), JSON.stringify(body, null, 2) + '\n', 'application/json')
}
