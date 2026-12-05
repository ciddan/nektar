// Draws the hummingbird's poses (poses.ts) on canvases.
import { POSES, type Pose } from './poses'

/** the palette, by the letters the poses use */
const COLORS: Record<string, string> = {
  D: '#00808f', // dark teal
  M: '#d43fce', // magenta crown
  O: '#fd8c21', // orange beak
  W: '#f6fcfc', // eye white
  T: '#00a8be', // teal body
  L: '#72daeb', // light wing
  R: '#6e1e3c', // dark red
  Y: '#f0a528', // yellow
  G: '#969696', // grey ground
}

/** A pose with its eyes shut: an eye-white pixel under the crown becomes body. */
function blinking(rows: string[]): string[] {
  return rows.map((row, y) =>
    [...row]
      .map((pixel, x) => (y > 0 && pixel === 'W' && rows[y - 1]![x] === 'M' ? 'T' : pixel))
      .join(''),
  )
}

/** A pose on its own canvas, each pixel `scale` px square. `noGround` leaves out the grey
 * ground, for when he sits on the message box instead. */
export function drawPose(
  pose: Pose,
  scale: number,
  { blink = false, noGround = false } = {},
): HTMLCanvasElement {
  const rows = blink ? blinking(POSES[pose]) : POSES[pose]
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 20 * scale
  const ctx = canvas.getContext('2d')!
  rows.forEach((row, y) =>
    [...row].forEach((pixel, x) => {
      if (pixel === '.' || (noGround && pixel === 'G')) return
      ctx.fillStyle = COLORS[pixel]!
      ctx.fillRect(x * scale, y * scale, scale, scale)
    }),
  )
  return canvas
}
