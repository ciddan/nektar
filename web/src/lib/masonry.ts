// The Files page's gallery (FilesGallery.svelte): tiles in columns, each picture in its own
// shape, each tile put in the column that is shortest so far, so that they read from left to
// right as they come.
import type { KeptFile } from './server-types'

export const TILE_SIZES = ['small', 'medium', 'large'] as const
export type TileSize = (typeof TILE_SIZES)[number]

/** About how wide a column is, in pixels, at each size. */
export const TILE_WIDTH: Record<TileSize, number> = { small: 100, medium: 160, large: 240 }

/** How many columns fit `width`, about `tile` wide each with `gap` between: two at least. */
export function columnCount(width: number, tile: number, gap: number): number {
  return Math.max(2, Math.round((width + gap) / (tile + gap)))
}

/** A tile's height for its width: a picture's own, kept within reason so that a panorama or
 * a long strip is still a tile; a square when its size isn't known; a card for another file. */
export function heightFor(file: KeptFile): number {
  if (!file.picture) return 0.8
  if (!file.width || !file.height) return 1
  return Math.min(2.4, Math.max(0.4, file.height / file.width))
}

/** The places in `heights` for each of `columns` columns, each in the shortest one so far, the
 * leftmost of equal ones. */
export function intoColumns(heights: number[], columns: number): number[][] {
  const placed: number[][] = Array.from({ length: columns }, () => [])
  const tall = Array.from({ length: columns }, () => 0)
  heights.forEach((height, at) => {
    const shortest = tall.indexOf(Math.min(...tall))
    placed[shortest]!.push(at)
    tall[shortest]! += height
  })
  return placed
}
