// Small things the browser tests do often.
import { crc32, deflateSync } from 'node:zlib'
import type { Page } from '@playwright/test'
import { strToU8, zipSync } from 'fflate'

export const TEXT_MODEL = 'qwen3:0.6b'
export const VISION_MODEL = 'qwen3.6-hauhau:35b-a3b'

/** Seed or inspect the same store the browser and the desktop app use. */
export async function storeRequest(base: string, path: string, method = 'GET', body?: unknown) {
  const response = await fetch(base + '/store' + path, {
    method,
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!response.ok)
    throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`)
  return response
}

export const chooseModel = (base: string, model: string) =>
  storeRequest(base, '/settings', 'PUT', { model })

export async function seedConversations(
  base: string,
  conversations: {
    id: string
    title: string
    created: number
    promptId?: string
    messages: object[]
  }[],
) {
  for (const { id, title, created, promptId, messages } of conversations) {
    const path = '/conversations/' + encodeURIComponent(id)
    const leaf = messages.length ? 'm' + (messages.length - 1) : null
    await storeRequest(base, path, 'PUT', { title, created, updated: created, promptId, leaf })
    // a line of messages, each following the one before, as a conversation from before branches
    for (const [position, message] of messages.entries()) {
      const parent = position ? 'm' + (position - 1) : null
      await storeRequest(base, path + '/messages/m' + position, 'PUT', {
        ...message,
        parent,
        created: created + position,
      })
    }
  }
}

/** The conversations the server has, newest first. */
export async function savedConversations(base: string) {
  return (await (await storeRequest(base, '/conversations')).json()) as {
    id: string
    title: string
  }[]
}

export async function savedMessages(base: string, title: string) {
  const saved = (await savedConversations(base)).find((conv) => conv.title === title)
  if (!saved) return []
  const detail = await storeRequest(base, '/conversations/' + encodeURIComponent(saved.id))
  return (await detail.json()).messages as object[]
}

/** A line of messages: a bird asked for and named, a summary of an earlier talk on the answer,
 * then a second question and its answer. */
export async function seedLine(base: string) {
  const path = '/conversations/line'
  await storeRequest(base, path, 'PUT', {
    title: 'Line',
    created: 1,
    updated: 1,
    promptId: null,
    leaf: 'a2',
  })
  const messages = [
    ['q1', null, 'user', 'Name a bird', undefined],
    ['a1', 'q1', 'assistant', 'A robin.', 'They talked about gardens.'],
    ['q2', 'a1', 'user', 'Another', undefined],
    ['a2', 'q2', 'assistant', 'A wren.', undefined],
  ] as const
  for (const [k, [id, parent, role, content, summary]] of messages.entries()) {
    await storeRequest(base, `${path}/messages/${id}`, 'PUT', {
      parent,
      created: 10 + k,
      role,
      content,
      ...(summary ? { summary } : {}),
    })
  }
}

export const savedLine = async (base: string) =>
  (await (await storeRequest(base, '/conversations/line')).json()) as {
    leaf: string | null
    messages: {
      id: string
      parent: string | null
      role: string
      content: string
      summary?: string
      edited?: number
      images?: string[]
    }[]
  }

export async function send(page: Page, text: string) {
  const box = page.getByPlaceholder('Write a message...')
  await box.fill(text)
  await box.press('Enter')
}

export const lastReply = (page: Page) => page.locator('.msg-asst').last()

/** Opens a saved conversation from the sidebar, and closes the sidebar again. */
export async function openConversation(page: Page, title: string) {
  await page.getByTitle('Conversations').click()
  await page.locator('.navsession', { hasText: title }).click()
  await page.getByTitle('Conversations').click()
}

/** One PNG chunk: its length, type, data and checksum. */
function pngChunk(kind: string, data: Buffer): Buffer {
  const typed = Buffer.concat([Buffer.from(kind, 'ascii'), data])
  const size = Buffer.alloc(4)
  size.writeUInt32BE(data.length)
  const check = Buffer.alloc(4)
  check.writeUInt32BE(crc32(typed))
  return Buffer.concat([size, typed, check])
}

/** A small one-colour PNG. */
export function png(width = 4, height = 4, rgb = [231, 102, 36]): Buffer {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, 2, 0, 0, 0], 8) // 8-bit RGB
  const row = Buffer.from([0, ...Array.from({ length: width }, () => rgb).flat()])
  const pixels = Buffer.concat(Array.from({ length: height }, () => row))
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', header),
    pngChunk('IDAT', deflateSync(pixels)),
    pngChunk('IEND', Buffer.alloc(0)),
  ])
}

/** A small PNG carrying ComfyUI's graphs as SaveImage writes them, a tEXt chunk for each (name,
 * a zero byte, the JSON); with `kind` "comf", as its animated PNG node does. */
export function comfyPng(graphs: Record<string, unknown>, kind = 'tEXt'): Buffer {
  const picture = png(8, 8)
  const afterHeader = 8 + 25
  const chunks = Object.entries(graphs).map(([name, graph]) =>
    pngChunk(kind, Buffer.from(`${name}\0${JSON.stringify(graph)}`, 'latin1')),
  )
  return Buffer.concat([picture.subarray(0, afterHeader), ...chunks, picture.subarray(afterHeader)])
}

/** A WebP's container holding only EXIF, with ComfyUI's graphs as its WebP node writes them:
 * "prompt:<json>" in the Model tag, "workflow:<json>" in Make. No picture: for a model that doesn't
 * read them. */
export function comfyWebp(graphs: { prompt?: unknown; workflow?: unknown }): Buffer {
  const tags = { prompt: 0x0110, workflow: 0x010f }
  const values = Object.entries(graphs).map(([name, graph]) => ({
    tag: tags[name as keyof typeof tags],
    text: Buffer.from(`${name}:${JSON.stringify(graph)}\0`),
  }))
  // a little-endian TIFF header, then one IFD of ASCII tags, then their text
  const ifdSize = 2 + values.length * 12 + 4
  const ifd = Buffer.alloc(ifdSize)
  ifd.writeUInt16LE(values.length)
  let offset = 8 + ifdSize
  values.forEach(({ tag, text }, i) => {
    const entry = 2 + i * 12
    ifd.writeUInt16LE(tag, entry)
    ifd.writeUInt16LE(2, entry + 2) // ASCII
    ifd.writeUInt32LE(text.length, entry + 4)
    ifd.writeUInt32LE(offset, entry + 8)
    offset += text.length
  })
  const header = Buffer.from([0x49, 0x49, 42, 0, 8, 0, 0, 0])
  const exif = Buffer.concat([header, ifd, ...values.map((v) => v.text)])
  const chunk = Buffer.alloc(8)
  chunk.write('EXIF', 0, 'ascii')
  chunk.writeUInt32LE(exif.length, 4)
  const padding = Buffer.alloc(exif.length % 2)
  const riff = Buffer.alloc(12)
  riff.write('RIFF', 0, 'ascii')
  riff.writeUInt32LE(4 + chunk.length + exif.length + padding.length, 4)
  riff.write('WEBP', 8, 'ascii')
  return Buffer.concat([riff, chunk, exif, padding])
}

/** A PDF of `pages`: a page with text shows it in Helvetica; an empty one is blank, as a scan
 * with no text reads. */
export function pdf(pages: string[]): Buffer {
  const objects: string[] = []
  const add = (body: string) => objects.push(body) // object n is objects[n - 1]
  add('<< /Type /Catalog /Pages 2 0 R >>')
  add('') // the page tree, once its kids are known
  add('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>')
  const kids: string[] = []
  for (const text of pages) {
    const page = objects.length + 1
    kids.push(`${page} 0 R`)
    if (!text) {
      add('<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] >>')
      continue
    }
    const content = `BT /F1 12 Tf 20 150 Td (${text.replace(/[()\\]/g, '\\$&')}) Tj ET`
    add(
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents ${page + 1} 0 R ` +
        '/Resources << /Font << /F1 3 0 R >> >> >>',
    )
    add(`<< /Length ${content.length} >>\nstream\n${content}\nendstream`)
  }
  objects[1] = `<< /Type /Pages /Kids [${kids.join(' ')}] /Count ${kids.length} >>`

  let file = '%PDF-1.4\n'
  const offsets = objects.map((body, i) => {
    const at = file.length
    file += `${i + 1} 0 obj\n${body}\nendobj\n`
    return at
  })
  const xref = file.length
  file += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`
  file += offsets.map((at) => `${String(at).padStart(10, '0')} 00000 n \n`).join('')
  file += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(file, 'latin1')
}

/** A Word document whose body is `body`, WordprocessingML inside <w:body>. */
export function docx(body: string): Buffer {
  const xml =
    '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
    '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">' +
    `<w:body>${body}</w:body></w:document>`
  return Buffer.from(zipSync({ 'word/document.xml': strToU8(xml) }))
}
