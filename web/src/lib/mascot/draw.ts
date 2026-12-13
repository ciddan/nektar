// Draws the hummingbird's poses (poses.ts) on canvases.
import { pageColors } from './palette'
import { POSES, type Pose } from './poses'

const isEye = (pixel: string | undefined) => pixel === 'W' || pixel === 'E'

/** A pose with its eye shut: the eye's top row becomes body and its bottom row a dark line. */
function blinking(rows: string[]): string[] {
  return rows.map((row, y) =>
    [...row]
      .map((pixel, x) => {
        if (!isEye(pixel)) return pixel
        return isEye(rows[y + 1]?.[x]) ? 'O' : 'E'
      })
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
  const colors = pageColors()
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 20 * scale
  const ctx = canvas.getContext('2d')!
  rows.forEach((row, y) =>
    [...row].forEach((pixel, x) => {
      if (pixel === '.' || (noGround && pixel === 'G')) return
      ctx.fillStyle = colors[pixel]!
      ctx.fillRect(x * scale, y * scale, scale, scale)
    }),
  )
  return canvas
}
