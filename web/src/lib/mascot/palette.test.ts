import { describe, expect, it } from 'vitest'
import { COLORS, REMOTE_COLORS } from './palette'

/** WCAG's relative luminance of a `#rrggbb` colour */
function luminance(hex: string) {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
}

function contrast(a: string, b: string) {
  const [x, y] = [luminance(a), luminance(b)]
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}

// the page's backgrounds behind the bird, in the dark and the light theme (styles/tokens.css)
const BACKGROUNDS = ['#111318', '#171a20', '#f5f6f8', '#ffffff']

describe('the blue bird', () => {
  it('is blue and purple where the local one is orange and red, his things orange', () => {
    expect(REMOTE_COLORS).toEqual({ ...COLORS, O: '#2f86eb', K: '#8e44d6', R: COLORS.O })
  })

  it('stands out from either theme by 3:1 or more', () => {
    for (const color of [REMOTE_COLORS.O!, REMOTE_COLORS.K!]) {
      for (const background of BACKGROUNDS) {
        expect(contrast(color, background), `${color} on ${background}`).toBeGreaterThanOrEqual(3)
      }
    }
  })
})
