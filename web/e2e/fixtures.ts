// What every browser test gets: its own stand-in FLM and its own backend in front of it, so no
// test sees another's conversations, settings or recorded requests.
import { test as base } from '@playwright/test'
import { freePort, startBackend, startFakeLlama } from './backend'
import { FakeFlm } from './fake-flm'

interface Fixtures {
  /** the stand-in flm serve, with the chat requests it received */
  flm: FakeFlm
  /** the page's address, served by a backend talking to `flm` */
  app: string
  /** the page's address, served by a backend whose FLM is not running */
  appWithoutFlm: string
  /** the page's address, served by a backend that starts flm serve (the stand-in), as the
   * desktop app does; its config file is backend/config.toml in the test's output folder */
  appStartingFlm: string
  /** the page's address, served by a backend with the stand-in llama.cpp router beside `flm` */
  appWithLlama: string
  /** the page's address, served by a backend beside `flm` that starts the stand-in router
   * itself, as the desktop app starts llama-server; its config file and log are in backend/ in
   * the test's output folder */
  appStartingLlama: string
  /** how long the stand-in router takes to load a model, in seconds */
  llamaLoadTime: number
}

export const test = base.extend<Fixtures>({
  llamaLoadTime: [0.3, { option: true }],

  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this pattern
  flm: async ({}, use) => {
    const flm = new FakeFlm()
    await flm.start()
    await use(flm)
    await flm.stop()
  },

  app: async ({ flm }, use, testInfo) => {
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'))
    await use(backend.url)
    await backend.stop()
  },

  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this pattern
  appWithoutFlm: async ({}, use, testInfo) => {
    const nobody = `http://127.0.0.1:${await freePort()}`
    const backend = await startBackend(nobody, testInfo.outputPath('backend'))
    await use(backend.url)
    await backend.stop()
  },

  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this pattern
  appStartingFlm: async ({}, use, testInfo) => {
    const nobody = `http://127.0.0.1:${await freePort()}`
    const backend = await startBackend(nobody, testInfo.outputPath('backend'), { startFlm: true })
    await use(backend.url)
    await backend.stop()
  },

  appWithLlama: async ({ flm, llamaLoadTime }, use, testInfo) => {
    const llama = await startFakeLlama(llamaLoadTime)
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      llamaUrl: llama.url,
    })
    await use(backend.url)
    await backend.stop()
    await llama.stop()
  },

  appStartingLlama: async ({ flm }, use, testInfo) => {
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      startLlama: true,
    })
    await use(backend.url)
    await backend.stop()
  },
})

export { expect } from '@playwright/test'
