// What every browser test gets: its own stand-in FLM and its own backend in front of it, so no
// test sees another's conversations, settings or recorded requests.
import { test as base } from '@playwright/test'
import {
  freePort,
  startBackend,
  startFakeHf,
  startFakeLlama,
  startFakeOpenAi,
  startFakeRunPod,
  startRegistry,
} from './backend'
import { FakeFlm } from './fake-flm'
import { hfRepo } from './gguf'

interface Fixtures {
  /** the stand-in flm serve, with the chat requests it received */
  flm: FakeFlm
  /** the page's address, served by a backend talking to `flm` */
  app: string
  /** the page's address, served by a backend that searches through the stand-in SearXNG beside
   * `flm` */
  appWithSearx: string
  /** the page's address, served by a backend that installs packages from the stand-in registry
   * (crates/nektar-server/tests/registry) */
  appWithRegistry: string
  /** a server that lists the skills that come with Nektar */
  appWithBuiltinSkills: string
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
  /** the stand-in Hugging Face's address, for the llama.cpp backends; it has one repository,
   * unsloth/tiny-GGUF (see `hfRepo`) */
  hf: string
  /** where the stand-in Hugging Face stops each file's first transfer, in bytes (0: it doesn't) */
  hfBreakAfter: number
  /** bytes a second the stand-in Hugging Face sends files at (0: as fast as it goes) */
  hfPace: number
  /** the memory of an NVIDIA card the backends have, in bytes, through the stand-in NVML
   * library (0: none, only the stand-in amdgpu GPU) */
  nvidiaMemory: number
  /** the backend has the stand-in Podman, so the model can run code, as it can by default
   * where Podman is installed; without it, a test's requests are those it makes */
  podman: boolean
  /** how often a training on the stand-in RunPod is asked after before it is done */
  trainingLooks: number
  /** the app with the stand-in RunPod behind it */
  appWithRunPod: string
  /** the stand-in OpenAI-compatible API's address, for Settings to set up */
  remoteApi: string
}

export const test = base.extend<Fixtures>({
  llamaLoadTime: [0.3, { option: true }],
  hfBreakAfter: [0, { option: true }],
  hfPace: [0, { option: true }],
  nvidiaMemory: [0, { option: true }],
  podman: [false, { option: true }],
  trainingLooks: [10, { option: true }],

  hf: async ({ hfBreakAfter, hfPace }, use, testInfo) => {
    const root = testInfo.outputPath('hf')
    hfRepo(root)
    const hf = await startFakeHf(root, hfBreakAfter, hfPace)
    await use(hf.url)
    await hf.stop()
  },

  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this pattern
  remoteApi: async ({}, use) => {
    const api = await startFakeOpenAi()
    await use(api.url)
    await api.stop()
  },

  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this pattern
  flm: async ({}, use) => {
    const flm = new FakeFlm()
    await flm.start()
    await use(flm)
    await flm.stop()
  },

  app: async ({ flm, nvidiaMemory, podman }, use, testInfo) => {
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      nvidiaMemory,
      podman,
    })
    await use(backend.url)
    await backend.stop()
  },

  appWithSearx: async ({ flm }, use, testInfo) => {
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), { searx: true })
    await use(backend.url)
    await backend.stop()
  },

  appWithRunPod: async ({ flm, podman, trainingLooks }, use, testInfo) => {
    const runpod = await startFakeRunPod(trainingLooks)
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      runpodUrl: runpod.url,
      podman,
    })
    await use(backend.url)
    await backend.stop()
    await runpod.stop()
  },

  appWithBuiltinSkills: async ({ flm }, use, testInfo) => {
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      builtinSkills: true,
    })
    await use(backend.url)
    await backend.stop()
  },

  appWithRegistry: async ({ flm }, use, testInfo) => {
    const registry = await startRegistry(testInfo.outputPath('registry'))
    // for the sandbox, which installs packages from it
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      podman: true,
      registry: registry.url,
      registryCa: registry.ca,
    })
    await use(backend.url)
    await backend.stop()
    await registry.stop()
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

  appWithLlama: async ({ flm, llamaLoadTime, hf }, use, testInfo) => {
    const llama = await startFakeLlama(llamaLoadTime)
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      llamaUrl: llama.url,
      hfUrl: hf,
    })
    await use(backend.url)
    await backend.stop()
    await llama.stop()
  },

  appStartingLlama: async ({ flm, hf, nvidiaMemory }, use, testInfo) => {
    const backend = await startBackend(flm.url, testInfo.outputPath('backend'), {
      startLlama: true,
      hfUrl: hf,
      nvidiaMemory,
    })
    await use(backend.url)
    await backend.stop()
  },
})

export { expect } from '@playwright/test'
