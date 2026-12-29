// What the seed scripts share (seed-files.ts, seed-chat.ts): the store's routes as the page
// calls them, an upload, and a picture of its own for every seed.
import { encodePng } from './png.ts'

/** Asks one of the store's routes of the server at `base`; throws what it says when it refuses. */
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
  return encodePng(width, height, pixels, { level: 1 })
}

export async function upload(base: string, bytes: Buffer, mime: string): Promise<string> {
  const response = await storeRequest(base, '/files', 'POST', new Uint8Array(bytes), mime)
  return ((await response.json()) as { hash: string }).hash
}
