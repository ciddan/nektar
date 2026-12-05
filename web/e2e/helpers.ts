// Small things the browser tests do often.
import { crc32, deflateSync } from 'node:zlib'
import type { Page } from '@playwright/test'

export const TEXT_MODEL = 'qwen3:0.6b'
export const VISION_MODEL = 'qwen3.6-hauhau:35b-a3b'

/** Saved storage the page finds when it loads, as if from an earlier visit. Only on the first
 * load: a reload keeps what the test changed since. */
async function seed(page: Page, key: string, value: unknown) {
  await page.addInitScript(
    ([name, json]) => {
      if (!localStorage.getItem(name)) localStorage.setItem(name, json)
    },
    [key, JSON.stringify(value)] as const,
  )
}

/** The model the test chats with, already chosen. */
export const chooseModel = (page: Page, model: string) => seed(page, 'nektar.settings', { model })

export const seedConversations = (page: Page, conversations: object[]) =>
  seed(page, 'nektar.convs', conversations)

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
