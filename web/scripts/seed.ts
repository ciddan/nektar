// What the seed scripts share (seed-files.ts, seed-chat.ts): the store's routes as the page
// calls them, an upload, and a picture of its own for every seed.
import { crc32, deflateSync } from 'node:zlib'

export async function storeRequest(
  base: string,
  path: string,
  method = 'GET',
  body?: BodyInit,
  type?: string,
) {
  const response = await fetch(base + '/store' + path, {
    method,
    headers: { 'X-Nektar-UI': '1', 'Content-Type': type ?? 'application/json' },
    body,
  })
  if (!response.ok)
    throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`)
  return response
}

function chunk(type: string, data: Buffer) {
  const length = Buffer.alloc(4)
  length.writeUInt32BE(data.length)
  const named = Buffer.concat([Buffer.from(type, 'latin1'), data])
  const sum = Buffer.alloc(4)
  sum.writeUInt32BE(crc32(named))
  return Buffer.concat([length, named, sum])
}

/** A PNG `width` by `height`: a gradient in colors of its own, with a little noise, about as
 * hard to pack as a photo is. */
export function picture(seed: number, width: number, height: number): Buffer {
  let state = seed * 2654435761 + 1
  const random = () => {
    state = (state * 1103515245 + 12345) >>> 0
    return state >>> 24
  }
  const [r, g, b] = [random(), random(), random()]
  const pixels = Buffer.alloc((width * 3 + 1) * height)
  let at = 0
  for (let y = 0; y < height; y++) {
    pixels[at++] = 0
    for (let x = 0; x < width; x++) {
      const noise = random() & 15
      pixels[at++] = (r + (x * 255) / width + noise) & 255
      pixels[at++] = (g + (y * 255) / height + noise) & 255
      pixels[at++] = (b + noise) & 255
    }
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, 2, 0, 0, 0], 8)
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(pixels, { level: 1 })),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

export async function upload(base: string, bytes: Buffer, mime: string): Promise<string> {
  const response = await storeRequest(base, '/files', 'POST', new Uint8Array(bytes), mime)
  return ((await response.json()) as { hash: string }).hash
}
