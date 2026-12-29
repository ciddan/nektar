// What every app test gets: the desktop app itself (target/debug/nektar), started and driven by
// WebKitGTK's own WebDriver, in front of its own stand-in FLM. Each app has its own port, and
// its own config, data and temporary folders, so it shares nothing with another test or with a
// Nektar the developer has open.
import { spawn, type ChildProcess } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { test as base } from '@playwright/test'
import { REPO, freePort, startBackend, writeCatalog } from '../backend'
import { safeEnvironment } from '../environment'
import { FakeFlm } from '../fake-flm'
import { whileRunning, type Running } from '../stand-in'
import { Session } from './webdriver'

export const APP_BINARY = join(REPO, 'target', 'debug', 'nektar')
const DRIVER = process.env.WEBKIT_WEBDRIVER ?? 'WebKitWebDriver'
const READY_WITHIN_MS = 15_000

export interface App {
  /** the WebDriver session driving the app's window */
  session: Session
  /** the address of the server the window shows: the app's own, or the one `appElsewhere`
   * names */
  url: string
  /** the app's environment, to start a second copy with */
  env: NodeJS.ProcessEnv
  /** the app's temporary folder */
  tmp: string
  /** the app's FLM address */
  flmUrl: string
  /** Quits the app and starts it again, with the same folders. */
  restart(): Promise<void>
}

interface Fixtures {
  /** the stand-in flm serve, with the chat requests it received */
  flm: FakeFlm
  /** no flm serve runs, so the app starts its own (the stand-in), as the user's would */
  appStartsFlm: boolean
  /** the app opens on a nektar-server of its own (NEKTAR_SERVER), as on one on another
   * machine, instead of starting its own */
  appElsewhere: boolean
  /** that server */
  elsewhere: Running | null
  app: App
}

export const test = base.extend<Fixtures>({
  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this pattern
  flm: async ({}, use) => {
    const flm = new FakeFlm()
    await whileRunning(
      flm.start().then(() => flm),
      use,
    )
  },

  appStartsFlm: [false, { option: true }],
  appElsewhere: [false, { option: true }],

  elsewhere: async ({ flm, appElsewhere }, use, testInfo) => {
    if (!appElsewhere) return use(null)
    await whileRunning(startBackend(flm.url, testInfo.outputPath('elsewhere')), use)
  },

  app: async ({ flm, appStartsFlm, elsewhere }, use, testInfo) => {
    const dir = testInfo.outputPath('app')
    const { modelList } = writeCatalog(dir)
    const folder = (name: string) => {
      mkdirSync(join(dir, name), { recursive: true })
      return join(dir, name)
    }
    // A private session bus gives this test its own app instance even when tests run in parallel.
    const bus = await startBus()
    try {
      const env: NodeJS.ProcessEnv = {
        // (no Podman, so no sandbox)
        ...safeEnvironment({ flmUrl: flm.url }),
        DBUS_SESSION_BUS_ADDRESS: bus.address,
        TAURI_WEBVIEW_AUTOMATION: 'true', // lets the driver control the window
        NEKTAR_BACKEND: appStartsFlm ? `http://127.0.0.1:${await freePort()}` : flm.url,
        NEKTAR_FLM_BIN: join(REPO, 'target', 'debug', 'fake-flm-cli'),
        FLM_CONFIG_PATH: modelList,
        FLM_MODEL_PATH: dir,
        XDG_CONFIG_HOME: folder('config'),
        // a debug build would otherwise keep its data in the checkout's .dev-data
        NEKTAR_DATA: folder('data/nektar'),
        XDG_DATA_HOME: folder('data'),
        XDG_CACHE_HOME: folder('cache'),
        XDG_STATE_HOME: folder('state'),
        TMPDIR: folder('tmp'),
      }
      if (elsewhere) env.NEKTAR_SERVER = elsewhere.url
      // the app starts llama-server: the stand-in, never one the developer has installed
      const fakeLlama = join(REPO, 'target', 'debug', 'fake-llama-server')
      writeFileSync(
        join(folder('config/nektar'), 'config.toml'),
        `[llama_server]\ncommand = "${fakeLlama}"\nextra_args = "--load-time 0.3"\n`,
      )

      const driver = await startDriver(env)
      const open = async () => {
        const session = await Session.start(driver.url, {
          'webkitgtk:browserOptions': { binary: APP_BINARY, args: [] },
        })
        try {
          return { session, url: await pageLoaded(session) }
        } catch (error) {
          await session.end().catch(() => {})
          throw error
        }
      }
      try {
        const app: App = {
          ...(await open()),
          env,
          tmp: env.TMPDIR!,
          flmUrl: env.NEKTAR_BACKEND!,
          async restart() {
            await app.session.end()
            Object.assign(app, await open())
          },
        }
        try {
          await use(app)
          if (testInfo.status !== testInfo.expectedStatus) {
            const screenshot = await app.session.screenshot().catch(() => null)
            if (screenshot)
              await testInfo.attach('window', { body: screenshot, contentType: 'image/png' })
            await testInfo.attach('log', { body: driver.log(), contentType: 'text/plain' })
          }
        } finally {
          await app.session.end().catch(() => {})
        }
      } finally {
        driver.stop()
      }
    } finally {
      bus.stop()
    }
  },
})

async function startBus() {
  const child = spawn('dbus-daemon', ['--session', '--nofork', '--print-address=1'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let output = ''
  let errors = ''
  child.stdout.on('data', (piece) => (output += piece))
  child.stderr.on('data', (piece) => (errors += piece))
  let broken = ''
  child.once('error', (error) => (broken = error.message))
  try {
    await until(async () => {
      if (broken) throw new Error(`dbus-daemon couldn't be started: ${broken}`)
      if (child.exitCode !== null) throw new Error(`D-Bus exited: ${errors}`)
      return output.includes('\n')
    }, 'The test D-Bus session did not start')
  } catch (error) {
    child.kill()
    throw error
  }
  return { address: output.split('\n')[0]!, stop: () => child.kill() }
}

/** Starts WebKitWebDriver on a free port; the apps it starts get its environment. It leads a
 * process group of its own, with the apps in it, so stopping it stops any app left open. */
async function startDriver(env: NodeJS.ProcessEnv) {
  const port = await freePort()
  const child: ChildProcess = spawn(DRIVER, [`--port=${port}`], {
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
    detached: true,
  })
  let output = ''
  child.stdout?.on('data', (piece) => (output += piece))
  child.stderr?.on('data', (piece) => (output += piece))
  const url = `http://127.0.0.1:${port}`
  let broken = ''
  child.once('error', (error) => (broken = error.message))
  const stop = () => {
    try {
      process.kill(-child.pid!, 'SIGTERM')
    } catch {
      // gone already, or never there
    }
  }
  try {
    await until(async () => {
      if (broken) throw new Error(`${DRIVER} couldn't be started: ${broken}`)
      if (child.exitCode !== null) throw new Error(`${DRIVER} exited:\n${output}`)
      const status = await fetch(`${url}/status`).catch(() => null)
      return status?.ok ?? false
    }, `${DRIVER} did not start`)
  } catch (error) {
    stop()
    throw error
  }
  return { url, log: () => output, stop }
}

/** Waits for the page to load from the address the app chose. */
async function pageLoaded(session: Session): Promise<string> {
  let url = ''
  await until(async () => {
    url = await session.url()
    if (!/^http:\/\/127\.0\.0\.1:\d+\//.test(url)) return false
    return (await session.run('return !!document.querySelector(".app")')) === true
  }, 'The window did not show Nektar')
  return new URL(url).origin
}

async function until(ready: () => Promise<boolean>, failure: string) {
  const deadline = Date.now() + READY_WITHIN_MS
  while (!(await ready())) {
    if (Date.now() > deadline) throw new Error(`${failure} within ${READY_WITHIN_MS} ms`)
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
}

export { expect } from '@playwright/test'
