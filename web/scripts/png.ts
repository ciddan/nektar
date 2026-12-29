// Writes PNGs, for the app's icons, the seed scripts and the browser tests.
import { crc32, deflateSync } from 'node:zlib'

/** One chunk of a PNG: its length, type, data and checksum. */
export function pngChunk(type: string, data: Uint8Array): Buffer {
  const size = Buffer.alloc(4)
  size.writeUInt32BE(data.length)
  const typed = Buffer.concat([Buffer.from(type, 'latin1'), data])
  const check = Buffer.alloc(4)
  check.writeUInt32BE(crc32(typed))
  return Buffer.concat([size, typed, check])
}

/** A PNG of `rows`: the pixels' bytes, RGB, or RGBA with `alpha`, each row after a zero byte.
 * `level`: how hard it is packed, as zlib has it. */
export function encodePng(
  width: number,
  height: number,
  rows: Uint8Array,
  { alpha = false, level }: { alpha?: boolean; level?: number } = {},
): Buffer {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, alpha ? 6 : 2, 0, 0, 0], 8) // 8 bits a channel
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', header),
    pngChunk('IDAT', deflateSync(rows, { level })),
    pngChunk('IEND', Buffer.alloc(0)),
  ])
}
