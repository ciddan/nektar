// Where each day's heading and each file go on the Files page (views/Files.svelte), as a list or
// a gallery, worked out before anything is drawn: a row's height is fixed and a tile's follows
// from its picture's shape (masonry.ts). With every place known, only what is on screen is drawn
// (`onScreen`), however many files have been read: a few dozen elements, not thousands.
import { columnCount, heightFor, intoColumns } from './masonry'
import type { KeptFile } from './server-types'

export interface Day {
  label: string
  files: KeptFile[]
}

/** A day's heading or a file, and where it goes, in pixels from the top of the list; in the
 * gallery, from its left too, and how wide. */
export type Placed = { top: number; height: number; left?: number; width?: number } & (
  | { kind: 'day'; key: string; label: string }
  | { kind: 'file'; key: string; file: KeptFile }
)

export interface Layout {
  placed: Placed[]
  /** the whole list's height */
  height: number
}

/** A row of the list, and a day's heading above its rows. */
export const ROW_HEIGHT = 52
export const LIST_DAY_HEIGHT = 36

/** The rows, under their days' headings, each as wide as the list. */
export function listLayout(days: Day[]): Layout {
  const placed: Placed[] = []
  let top = 0
  for (const day of days) {
    placed.push({
      kind: 'day',
      key: 'day:' + day.label,
      label: day.label,
      top,
      height: LIST_DAY_HEIGHT,
    })
    top += LIST_DAY_HEIGHT
    for (const file of day.files) {
      placed.push({ kind: 'file', key: file.hash, file, top, height: ROW_HEIGHT })
      top += ROW_HEIGHT
    }
  }
  return { placed, height: top }
}

/** A day's heading in the gallery, and the gap between tiles. */
export const GALLERY_DAY_HEIGHT = 34
export const GALLERY_GAP = 8

/** Each day's tiles in columns about `tile` wide across `width`, each in the shortest column so
 * far, under the day's heading; the next day starts under its tallest column. */
export function galleryLayout(days: Day[], width: number, tile: number): Layout {
  const gap = GALLERY_GAP
  const columns = columnCount(width, tile, gap)
  const columnWidth = Math.max(0, (width - gap * (columns - 1)) / columns)
  const placed: Placed[] = []
  let top = 0
  for (const day of days) {
    placed.push({
      kind: 'day',
      key: 'day:' + day.label,
      label: day.label,
      top,
      left: 0,
      width,
      height: GALLERY_DAY_HEIGHT,
    })
    top += GALLERY_DAY_HEIGHT
    const bottoms = Array.from({ length: columns }, () => top)
    intoColumns(day.files.map(heightFor), columns).forEach((places, column) => {
      for (const at of places) {
        const file = day.files[at]!
        const height = columnWidth * heightFor(file)
        const left = column * (columnWidth + gap)
        placed.push({
          kind: 'file',
          key: file.hash,
          file,
          top: bottoms[column]!,
          left,
          width: columnWidth,
          height,
        })
        bottoms[column]! += height + gap
      }
    })
    top = Math.max(...bottoms)
  }
  return { placed, height: top }
}

/** What of the layout is between `from` and `to`, in pixels from its top, in its order. */
export const within = (layout: Layout, from: number, to: number): Placed[] =>
  layout.placed.filter((place) => place.top < to && place.top + place.height > from)

/** Calls `seen` with the part of `node` that is on screen, and a screen's height more above and
 * below, in pixels from its top: at once, and as the page scrolls or the window changes size,
 * once a frame at most. Whatever scrolls, the window or an element around it. */
export function onScreen(node: HTMLElement, seen: (from: number, to: number) => void) {
  let frame = 0
  const measure = () => {
    frame = 0
    const top = node.getBoundingClientRect().top
    const screen = window.innerHeight
    seen(-top - screen, screen - top + screen)
  }
  const later = () => {
    if (!frame) frame = requestAnimationFrame(measure)
  }
  measure()
  document.addEventListener('scroll', later, { capture: true, passive: true })
  window.addEventListener('resize', later)
  return {
    destroy() {
      cancelAnimationFrame(frame)
      document.removeEventListener('scroll', later, { capture: true })
      window.removeEventListener('resize', later)
    },
  }
}
