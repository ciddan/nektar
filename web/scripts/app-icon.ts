// Draws the app icon: the standing hummingbird (src/lib/mascot) on a dark rounded tile, as a
// 1024 px PNG. `pnpm icons` draws it and has Tauri make the sizes Linux uses from it.
//
// Given a folder too, it draws the web app's icons there, which a phone shows when the page is
// installed: the tile at 192 and 512 px, and a "maskable" one at each size, a full square the
// phone cuts into its own shape, the bird small enough to stay inside any of them. And each of
// those with the blue bird, icon-remote-*, which the server gives a page it serves to another
// machine.
//
//     node scripts/app-icon.ts OUT.png [WEB_DIR]
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { crc32, deflateSync } from 'node:zlib'
import { COLORS, REMOTE_COLORS, type Palette } from '../src/lib/mascot/palette.ts'
import { POSES } from '../src/lib/mascot/poses.ts'

const TILE = '#171a20' // the dark theme's surface
const ROUNDED = 225 / 1024 // the tile's corners, of its size
const BIRD = 0.7 // of the tile, at most
const MASKED_BIRD = 0.56 // inside the circle that maskable icons keep, 80% of the square

interface Icon {
  size: number
  /** of the size; 0 for a full square */
  rounded: number
  /** the most of the size the bird may take */
  bird: number
  colors: Palette
}

const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16))

/** RGBA pixels, row by row. */
function draw({ size, rounded, bird, colors }: Icon): Uint8Array {
  const radius = rounded * size
  const pixels = new Uint8Array(size * size * 4)
  // The tile, its corners smoothed by how much of each pixel they cover.
  const tile = rgb(TILE)
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const dx = Math.max(radius - x - 0.5, x + 0.5 - (size - radius), 0)
      const dy = Math.max(radius - y - 0.5, y + 0.5 - (size - radius), 0)
      const coverage = radius > 0 ? Math.min(1, Math.max(0, radius - Math.hypot(dx, dy) + 0.5)) : 1
      pixels.set([...tile, Math.round(coverage * 255)], (y * size + x) * 4)
    }
  }
  // The bird: its own pixels, without the ground, scaled up whole and centred.
  const rows = POSES.stand.map((row) => row.replaceAll('G', '.'))
  const drawn = rows
    .flatMap((row, y) => [...row].map((c, x) => ({ c, x, y })))
    .filter((p) => p.c !== '.')
  const left = Math.min(...drawn.map((p) => p.x))
  const top = Math.min(...drawn.map((p) => p.y))
  const width = Math.max(...drawn.map((p) => p.x)) - left + 1
  const height = Math.max(...drawn.map((p) => p.y)) - top + 1
  // whole pixels, so the bird stays sharp
  const scale = Math.floor((size * bird) / Math.max(width, height))
  const offsetX = Math.round((size - width * scale) / 2)
  const offsetY = Math.round((size - height * scale) / 2)
  for (const { c, x, y } of drawn) {
    const color = [...rgb(colors[c]!), 255]
    for (let py = 0; py < scale; py++) {
      for (let px = 0; px < scale; px++) {
        const at =
          ((offsetY + (y - top) * scale + py) * size + offsetX + (x - left) * scale + px) * 4
        pixels.set(color, at)
      }
    }
  }
  return pixels
}

function chunk(type: string, data: Uint8Array): Buffer {
  const size = Buffer.alloc(4)
  size.writeUInt32BE(data.length)
  const typed = Buffer.concat([Buffer.from(type, 'latin1'), data])
  const check = Buffer.alloc(4)
  check.writeUInt32BE(crc32(typed))
  return Buffer.concat([size, typed, check])
}

function png(size: number, pixels: Uint8Array): Buffer {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(size, 0)
  header.writeUInt32BE(size, 4)
  header.set([8, 6, 0, 0, 0], 8) // 8-bit RGBA
  const rows = Buffer.alloc(size * (size * 4 + 1))
  for (let y = 0; y < size; y++) {
    rows.set(pixels.subarray(y * size * 4, (y + 1) * size * 4), y * (size * 4 + 1) + 1)
  }
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(rows)),
    chunk('IEND', new Uint8Array()),
  ])
}

function write(path: string, icon: Icon) {
  writeFileSync(path, png(icon.size, draw(icon)))
}

const [out, web] = process.argv.slice(2)
if (!out) throw new Error('usage: node scripts/app-icon.ts OUT.png [WEB_DIR]')
write(out, { size: 1024, rounded: ROUNDED, bird: BIRD, colors: COLORS })
if (web) {
  for (const [prefix, colors] of [
    ['icon', COLORS],
    ['icon-remote', REMOTE_COLORS],
  ] as const) {
    for (const size of [192, 512]) {
      write(join(web, `${prefix}-${size}.png`), { size, rounded: ROUNDED, bird: BIRD, colors })
      write(join(web, `${prefix}-maskable-${size}.png`), {
        size,
        rounded: 0,
        bird: MASKED_BIRD,
        colors,
      })
    }
  }
}
