// The page served to another machine, as a reverse proxy forwards it under a name the server
// allows (--allow-host): the hummingbird is blue with a purple crest, the tab says which machine
// the server is on, and the icons are the blue bird's. Under this machine's own name he stays
// orange. The name stands in for the one Caddy serves over Tailscale: Chromium takes any name
// under .localhost to this machine, as a secure context, as https is; the server knows only
// localhost itself as its own.
import type { Page } from '@playwright/test'
import { startBackend } from './backend'
import { expect, test } from './fixtures'

const NAME = 'tower.localhost'

const ORANGE = '#f2801f'
const BLUE = '#2f86eb'
const RED = '#e2462f'
const PURPLE = '#8e44d6'

/** the colours drawn on the rail's logo and on the bird on the message box */
async function birdColors(page: Page) {
  const logo = page.locator('.rail__logo canvas')
  const mascot = page.getByRole('img', { name: "Nektar's hummingbird" }).locator('canvas')
  await expect(logo).toBeVisible()
  await expect(mascot).toBeVisible()
  const colors = async (canvas: typeof logo) =>
    canvas.evaluate((el: HTMLCanvasElement) => {
      const { data } = el.getContext('2d')!.getImageData(0, 0, el.width, el.height)
      const seen = new Set<string>()
      for (let i = 0; i < data.length; i += 4) {
        if (data[i + 3] !== 255) continue
        seen.add(
          '#' + [...data.subarray(i, i + 3)].map((c) => c.toString(16).padStart(2, '0')).join(''),
        )
      }
      return [...seen]
    })
  // the bird on the message box may still be on his way in
  await expect.poll(() => colors(mascot).then((seen) => seen.length)).toBeGreaterThan(3)
  return { logo: await colors(logo), mascot: await colors(mascot) }
}

test('under a name a proxy forwards, the bird is blue and the page names its machine; under localhost, orange', async ({
  page,
  flm,
}, testInfo) => {
  const backend = await startBackend(flm.url, testInfo.outputPath('backend'), { allowHost: NAME })
  const elsewhere = `http://${NAME}:${new URL(backend.url).port}/`
  try {
    await page.goto(elsewhere)
    await expect(page.locator('html')).toHaveAttribute('data-place', 'remote')
    // from the page, as the browser knows the name, with the page's header: without it, a
    // request that comes through the proxy's name needs an app's key
    const { hostname } = await page.evaluate(() =>
      fetch('/server', { headers: { 'X-Nektar-UI': '1' } }).then(
        (r) => r.json() as Promise<{ hostname: string }>,
      ),
    )
    await expect(page).toHaveTitle(`Nektar — ${hostname}`)
    await expect(page.locator('link[rel=icon]')).toHaveAttribute('href', '/icon-remote-192.png')
    // the installed app's icons, and whether each is there
    const served = await page.evaluate(async () => {
      const { icons } = (await (await fetch('/manifest.webmanifest')).json()) as {
        icons: { src: string }[]
      }
      return Promise.all(icons.map(async ({ src }) => [src, (await fetch(src)).status] as const))
    })
    expect(served).toHaveLength(4)
    for (const [src, status] of served) {
      expect(src).toMatch(/^\/icon-remote-/)
      expect(status, src).toBe(200)
    }
    for (const colors of Object.values(await birdColors(page))) {
      expect(colors).toEqual(expect.arrayContaining([BLUE, PURPLE, '#fbefdc', '#2f8a52']))
      expect(colors).not.toContain(ORANGE)
      expect(colors).not.toContain(RED)
    }

    await page.goto(backend.url)
    await expect(page.locator('html')).not.toHaveAttribute('data-place', /./)
    await expect(page).toHaveTitle('Nektar')
    await expect(page.locator('link[rel=icon]')).toHaveAttribute('href', '/icon-192.png')
    for (const colors of Object.values(await birdColors(page))) {
      expect(colors).toEqual(expect.arrayContaining([ORANGE, RED]))
      expect(colors).not.toContain(BLUE)
      expect(colors).not.toContain(PURPLE)
    }
  } finally {
    await backend.stop()
  }
})
