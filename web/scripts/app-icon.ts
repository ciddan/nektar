// Draws the app icon: the standing hummingbird (src/lib/mascot) on a dark rounded tile, as a
// 1024 px PNG. `pnpm icons` draws it and has Tauri make the sizes Linux uses from it.
//
//     node scripts/app-icon.ts OUT.png
import { writeFileSync } from 'node:fs'
import { crc32, deflateSync } from 'node:zlib'
import { COLORS } from '../src/lib/mascot/palette.ts'
import { POSES } from '../src/lib/mascot/poses.ts'

const SIZE = 1024
const TILE = '#171a20' // the dark theme's surface
const RADIUS = 225 // the tile's corners
const BIRD = 0.7 // of the tile, at most

const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16))

/** RGBA pixels, row by row. */
function draw(): Uint8Array {
  const pixels = new Uint8Array(SIZE * SIZE * 4)
  // The tile, its corners smoothed by how much of each pixel they cover.
  const tile = rgb(TILE)
  for (let y = 0; y < SIZE; y++) {
    for (let x = 0; x < SIZE; x++) {
      const dx = Math.max(RADIUS - x - 0.5, x + 0.5 - (SIZE - RADIUS), 0)
      const dy = Math.max(RADIUS - y - 0.5, y + 0.5 - (SIZE - RADIUS), 0)
      const coverage = Math.min(1, Math.max(0, RADIUS - Math.hypot(dx, dy) + 0.5))
      pixels.set([...tile, Math.round(coverage * 255)], (y * SIZE + x) * 4)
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
  const scale = Math.floor((SIZE * BIRD) / Math.max(width, height))
  const offsetX = Math.round((SIZE - width * scale) / 2)
  const offsetY = Math.round((SIZE - height * scale) / 2)
  for (const { c, x, y } of drawn) {
    const color = [...rgb(COLORS[c]!), 255]
    for (let py = 0; py < scale; py++) {
      for (let px = 0; px < scale; px++) {
        const at =
          ((offsetY + (y - top) * scale + py) * SIZE + offsetX + (x - left) * scale + px) * 4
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

function png(pixels: Uint8Array): Buffer {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(SIZE, 0)
  header.writeUInt32BE(SIZE, 4)
  header.set([8, 6, 0, 0, 0], 8) // 8-bit RGBA
  const rows = Buffer.alloc(SIZE * (SIZE * 4 + 1))
  for (let y = 0; y < SIZE; y++) {
    rows.set(pixels.subarray(y * SIZE * 4, (y + 1) * SIZE * 4), y * (SIZE * 4 + 1) + 1)
  }
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(rows)),
    chunk('IEND', new Uint8Array()),
  ])
}

const out = process.argv[2]
if (!out) throw new Error('usage: node scripts/app-icon.ts OUT.png')
writeFileSync(out, png(draw()))
