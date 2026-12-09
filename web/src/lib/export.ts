// A conversation saved as a file: Markdown to read, JSON to keep or process.
import type { Conv } from './convs.svelte'
import { findPrompt, promptName } from './prompts.svelte'
import { getPicture } from './store-api'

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

async function pictureData(hash: string): Promise<string> {
  const blob = await getPicture(hash)
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.addEventListener('load', () => resolve(String(reader.result)), { once: true })
    reader.addEventListener('error', () => reject(reader.error), { once: true })
    reader.readAsDataURL(blob)
  })
}

export async function exportMarkdown(conv: Conv) {
  const turns = await Promise.all(
    conv.messages.map(async (m) => {
      const who = m.role === 'user' ? 'You' : 'Nektar'
      const docs = m.docs?.length
        ? m.docs.map((d) => `_Attached: ${d.name}_`).join('\n') + '\n\n'
        : ''
      const images = await Promise.all((m.images ?? []).map(pictureData))
      const pictures = images.map((url) => `![Attached picture](${url})\n\n`).join('')
      return `**${who}**\n\n${docs}${pictures}${m.content}`
    }),
  )
  download(
    fileName(conv, 'md'),
    `# ${conv.title}\n\n${turns.join('\n\n---\n\n')}\n`,
    'text/markdown',
  )
}

export async function exportJson(conv: Conv, model: string | null) {
  const messages = await Promise.all(
    conv.messages.map(async (m) => ({
      role: m.role,
      content: m.content,
      ...(m.reasoning ? { reasoning: m.reasoning } : {}),
      ...(m.docs?.length
        ? { documents: m.docs.map(({ name, pages, text }) => ({ name, pages, text })) }
        : {}),
      ...(m.images?.length ? { images: await Promise.all(m.images.map(pictureData)) } : {}),
    })),
  )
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
