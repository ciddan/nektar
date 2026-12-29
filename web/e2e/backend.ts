// Starts nektar-server for one test. It serves the page from web/dist and runs the stand-in
// `flm` command. With --port 0, the server names its free port in the first line it prints.
import { spawn, type ChildProcess } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { CATALOG } from './fake-flm'

export const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
const READY_WITHIN_MS = 10_000

export interface Backend {
  url: string
  stop(): Promise<void>
}

/** The ports `freePort` gives out: below those the system picks from itself (from 32768 on Linux,
 * 49152 on a Mac), so that no other test's server is given one that nothing is to answer at.
 * Each of Playwright's workers has its own share of them. */
const PORTS = { from: 20_000, each: 500, shares: 24 }
const share =
  PORTS.from + (Number(process.env.TEST_PARALLEL_INDEX ?? 0) % PORTS.shares) * PORTS.each
/** the one given out last, in the share; begun anywhere, as another run may be going on */
let given = Math.floor(Math.random() * PORTS.each)

/** a port nothing listens on (for a backend whose FLM is not running) */
export async function freePort(): Promise<number> {
  for (let tries = 0; tries < PORTS.each; tries++) {
    given = (given + 1) % PORTS.each
    if (await isFree(share + given)) return share + given
  }
  throw new Error(`No port is free from ${share} to ${share + PORTS.each - 1}`)
}

function isFree(port: number): Promise<boolean> {
  return new Promise((done) => {
    const probe = createServer()
    probe.once('error', () => done(false))
    probe.listen(port, '127.0.0.1', () => probe.close(() => done(true)))
  })
}

/** FLM's catalog and models folder in `dir`, with hauhau and qwen3:0.6b installed */
export function writeCatalog(dir: string) {
  const modelList = join(dir, 'model_list.json')
  const modelsDir = join(dir, 'models')
  mkdirSync(dir, { recursive: true })
  writeFileSync(modelList, JSON.stringify(CATALOG))
  for (const name of ['Qwen3.6-35B-A3B-Hauhau-NPU2', 'Qwen3-0.6B-NPU2', 'Embed-Small-NPU2']) {
    mkdirSync(join(modelsDir, name), { recursive: true })
    writeFileSync(join(modelsDir, name, 'config.json'), '{}')
  }
  const partial = join(modelsDir, 'Qwen3.6-27B_gpuep')
  mkdirSync(partial, { recursive: true })
  writeFileSync(join(partial, 'config.json'), '{}')
  writeFileSync(join(partial, 'weights.bin.part'), 'partial')
  return { modelList, modelsDir }
}

/** A stand-in for /sys/class/drm in `dir`: one GPU, 37% busy, holding 12 of 24 GB. */
function writeGpu(dir: string) {
  const device = join(dir, 'drm', 'card1', 'device')
  mkdirSync(device, { recursive: true })
  writeFileSync(join(device, 'gpu_busy_percent'), '37\n')
  writeFileSync(join(device, 'mem_info_gtt_used'), '12884901888\n')
  writeFileSync(join(device, 'mem_info_gtt_total'), '25769803776\n')
  return join(dir, 'drm')
}

/** the address in the backend's startup line, "nektar: http://127.0.0.1:PORT  (...)" */
function servingAt(server: ChildProcess, log: () => string): Promise<string> {
  return new Promise((found, reject) => {
    const timer = setTimeout(
      () => fail(`the backend did not start within ${READY_WITHIN_MS} ms`),
      READY_WITHIN_MS,
    )
    const fail = (why: string) => {
      clearTimeout(timer)
      reject(new Error(`${why}:\n${log()}`))
    }
    server.stdout?.on('data', () => {
      const url = /^nektar: (http:\/\/\S+)/m.exec(log())?.[1]
      if (url) {
        clearTimeout(timer)
        found(url)
      }
    })
    server.once('exit', () => fail('the backend exited'))
  })
}

/** The stand-in llama.cpp router, on a free port; a model takes `loadTime` seconds to load. */
export async function startFakeLlama(loadTime = 0.3): Promise<Backend> {
  const command = join(REPO, 'target', 'debug', 'fake-llama-server')
  const llama = spawn(command, ['--port', '0', '--load-time', String(loadTime)], {
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let output = ''
  const url = await new Promise<string>((found, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`no fake llama-server:\n${output}`)),
      READY_WITHIN_MS,
    )
    llama.stdout?.on('data', (piece) => {
      output += piece
      const announced = /fake llama-server on (http:\/\/\S+)/.exec(output)?.[1]
      if (announced) {
        clearTimeout(timer)
        found(announced)
      }
    })
    llama.stderr?.on('data', (piece) => (output += piece))
  })
  return {
    url,
    stop: () =>
      new Promise((done) => {
        if (llama.exitCode !== null) return done()
        llama.once('exit', () => done())
        llama.kill()
      }),
  }
}

/** The stand-in OpenAI-compatible API, on a free port; its key is `FAKE_OPENAI_KEY`. */
/** The stand-in package registry (crates/nektar-server/tests/registry): npm's, JSR's and
 * PyPI's few packages, for the installs the stand-in podman makes with this machine's package
 * managers. Over https, as the registries are: `ca` is the certificate they are given to trust,
 * made in `certificates`. */
export async function startRegistry(certificates: string): Promise<Backend & { ca: string }> {
  const command = join(REPO, 'crates', 'nektar-server', 'tests', 'registry')
  const registry = spawn(command, [certificates], { stdio: ['ignore', 'pipe', 'pipe'] })
  let output = ''
  const url = await new Promise<string>((found, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`no stand-in registry:\n${output}`)),
      READY_WITHIN_MS,
    )
    registry.stdout?.on('data', (piece) => {
      output += piece
      // it prints its port, a line of its own
      const port = /^(\d+)\n/.exec(output)?.[1]
      if (port) {
        clearTimeout(timer)
        found(`https://127.0.0.1:${port}`)
      }
    })
    registry.stderr?.on('data', (piece) => (output += piece))
  })
  return {
    url,
    ca: join(certificates, 'ca.pem'),
    stop: () =>
      new Promise((done) => {
        if (registry.exitCode !== null) return done()
        registry.once('exit', () => done())
        registry.kill()
      }),
  }
}

export async function startFakeOpenAi(): Promise<Backend> {
  const command = join(REPO, 'target', 'debug', 'fake-openai')
  const api = spawn(command, ['--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] })
  let output = ''
  const url = await new Promise<string>((found, reject) => {
    const timer = setTimeout(() => reject(new Error(`no fake openai:\n${output}`)), READY_WITHIN_MS)
    api.stdout?.on('data', (piece) => {
      output += piece
      const announced = /fake openai on (http:\/\/\S+)/.exec(output)?.[1]
      if (announced) {
        clearTimeout(timer)
        found(announced)
      }
    })
    api.stderr?.on('data', (piece) => (output += piece))
  })
  return {
    url,
    stop: () =>
      new Promise((done) => {
        if (api.exitCode !== null) return done()
        api.once('exit', () => done())
        api.kill()
      }),
  }
}

/** The stand-in RunPod, on a free port; its key is `FAKE_RUNPOD_KEY`. A training is done once the
 * server has asked after it `looks` times. */
export async function startFakeRunPod(looks = 10): Promise<Backend> {
  const command = join(REPO, 'target', 'debug', 'fake-runpod')
  const args = ['--port', '0', '--looks', String(looks)]
  const runpod = spawn(command, args, { stdio: ['ignore', 'pipe', 'pipe'] })
  let output = ''
  const url = await new Promise<string>((found, reject) => {
    const timer = setTimeout(() => reject(new Error(`no fake runpod:\n${output}`)), READY_WITHIN_MS)
    runpod.stdout?.on('data', (piece) => {
      output += piece
      const announced = /fake runpod on (http:\/\/\S+)/.exec(output)?.[1]
      if (announced) {
        clearTimeout(timer)
        found(announced)
      }
    })
    runpod.stderr?.on('data', (piece) => (output += piece))
  })
  return {
    url,
    stop: () =>
      new Promise((done) => {
        if (runpod.exitCode !== null) return done()
        runpod.once('exit', () => done())
        runpod.kill()
      }),
  }
}

/** The key the stand-in OpenAI-compatible API takes. */
export const FAKE_OPENAI_KEY = 'sk-fake-key'
/** the stand-in RunPod's key and template (crates/fake-flm/src/runpod.rs) */
export const FAKE_RUNPOD_KEY = 'rpa_fake_key'
export const FAKE_RUNPOD_TEMPLATE = 'fake1template'

/** The stand-in Hugging Face, serving the repositories in `root`, on a free port. With
 * `breakAfter`, each file's first transfer stops after that many bytes, and Nektar tries again a
 * second later. */
export async function startFakeHf(root: string, breakAfter = 0, pace = 0): Promise<Backend> {
  const command = join(REPO, 'target', 'debug', 'fake-hf')
  const args = ['--root', root, '--port', '0']
  if (breakAfter) args.push('--break-after', String(breakAfter))
  if (pace) args.push('--pace', String(pace))
  const hf = spawn(command, args, { stdio: ['ignore', 'pipe', 'pipe'] })
  let output = ''
  const url = await new Promise<string>((found, reject) => {
    const timer = setTimeout(() => reject(new Error(`no fake hf:\n${output}`)), READY_WITHIN_MS)
    hf.stdout?.on('data', (piece) => {
      output += piece
      const announced = /fake hf on (http:\/\/\S+)/.exec(output)?.[1]
      if (announced) {
        clearTimeout(timer)
        found(announced)
      }
    })
    hf.stderr?.on('data', (piece) => (output += piece))
  })
  return {
    url,
    stop: () =>
      new Promise((done) => {
        if (hf.exitCode !== null) return done()
        hf.once('exit', () => done())
        hf.kill()
      }),
  }
}

/** Starts the backend in front of `flmUrl`, its catalog files, config file and logs in `dir`.
 * With `startFlm`, it starts flm serve (the stand-in) there when nothing answers; with
 * `llamaUrl`, llama.cpp's models are listed beside FLM's; with `startLlama`, it starts the
 * stand-in router itself, as the desktop app starts llama-server; with `hfUrl`, it downloads
 * from that stand-in Hugging Face (without, from nowhere); with `nvidiaMemory`, it has an NVIDIA
 * card of that many bytes, through the stand-in NVML library; with `searx`, it searches through
 * the stand-in SearXNG beside `flmUrl`. */
/** The stand-in podman (crates/nektar-server/tests/fake-podman), its state in `dir`/podman: a
 * script to run in its place. A test reaches the state by `podmanState`. */
function fakePodman(dir: string): string {
  const state = join(dir, 'podman')
  mkdirSync(state, { recursive: true })
  const fake = join(REPO, 'crates', 'nektar-server', 'tests', 'fake-podman')
  const script = join(dir, 'podman.sh')
  writeFileSync(script, `#!/bin/sh\nFAKE_PODMAN_DIR='${state}' exec '${fake}' "$@"\n`, {
    mode: 0o755,
  })
  return script
}

/** Where the stand-in podman of a backend started in `dir` keeps its state. */
export const podmanState = (dir: string) => join(dir, 'podman')

export async function startBackend(
  flmUrl: string,
  dir: string,
  {
    startFlm = false,
    llamaUrl = '',
    startLlama = false,
    hfUrl = '',
    nvidiaMemory = 0,
    searx = false,
    allowHost = '',
    registry = '',
    registryCa = '',
    builtinSkills = false,
    podman = false,
    runpodUrl = '',
  } = {},
): Promise<Backend> {
  const { modelList, modelsDir } = writeCatalog(dir)
  if (startLlama) {
    const command = join(REPO, 'target', 'debug', 'fake-llama-server')
    const settings = `[llama_server]\ncommand = "${command}"\nextra_args = "--load-time 0.3"\n`
    writeFileSync(join(dir, 'config.toml'), settings)
  }
  // the developer's own NEKTAR_* settings and Hugging Face token must not reach the server
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) => !name.startsWith('NEKTAR_') && name !== 'HF_TOKEN',
    ),
  )
  // never the real Hugging Face: port 9 answers nothing
  env.NEKTAR_HF_URL = hfUrl || 'http://127.0.0.1:9'
  // nor the real RunPod, where a pod costs money
  env.NEKTAR_RUNPOD_URL = runpodUrl || 'http://127.0.0.1:9/v2'
  // nor the real DuckDuckGo: the stand-in FLM answers with its bot check
  env.NEKTAR_DUCKDUCKGO = flmUrl + '/duckduckgo'
  // nor the machine's own Podman: the stand-in, or none
  env.NEKTAR_PODMAN = podman ? fakePodman(dir) : ''
  // nor the real package registries: the stand-in's, or port 9, where nothing answers
  const registries = registry || 'https://127.0.0.1:9'
  env.NEKTAR_NPM_REGISTRY = registries + '/npm/'
  env.NEKTAR_JSR_URL = registries + '/jsr/'
  env.NEKTAR_JSR_NPM_REGISTRY = registries + '/jsr-npm/'
  env.NEKTAR_PYPI_INDEX = registries + '/pypi/simple'
  if (registryCa) env.NEKTAR_REGISTRY_CA = registryCa
  // a pod is looked at often, not every ten seconds: a training goes on a step at each look
  env.NEKTAR_RUNPOD_EVERY_MS = '100'
  // none of the skills that come with Nektar, unless the test is of them: a test's skills are
  // those it adds
  env.NEKTAR_BUILTIN_SKILLS = builtinSkills ? '1' : '0'

  if (searx) env.NEKTAR_SEARX = flmUrl + '/searx'
  env.FLM_CONFIG_PATH = modelList
  env.FLM_MODEL_PATH = dir
  env.NEKTAR_CONFIG = join(dir, 'config.toml')
  env.XDG_STATE_HOME = join(dir, 'state')
  env.NEKTAR_LLAMA_MODELS = join(dir, 'llama-store')
  // the machine's own GPU would make the Monitor's numbers vary
  env.NEKTAR_DRM_DIR = writeGpu(dir)
  env.NEKTAR_NVML = nvidiaMemory ? join(REPO, 'target', 'debug', 'libfake_nvml.so') : ''
  env.FAKE_NVML_TOTAL = String(nvidiaMemory)
  // port 0: the system picks a free one, and the backend names it in its startup line
  const args = ['--port', '0', '--backend', flmUrl]
  args.push('--data-dir', join(dir, 'data'))
  args.push('--model-list', modelList, '--models-dir', modelsDir)
  args.push('--flm-bin', join(REPO, 'target', 'debug', 'fake-flm-cli'))
  if (startFlm) args.push('--start-flm')
  if (startLlama) args.push('--start-llama')
  if (llamaUrl) args.push('--llama-url', llamaUrl)
  if (allowHost) args.push('--allow-host', allowHost)
  const command = join(REPO, 'target', 'debug', 'nektar-server')
  const server = spawn(command, args, { cwd: REPO, env, stdio: ['ignore', 'pipe', 'pipe'] })
  let output = ''
  server.stdout?.on('data', (piece) => (output += piece))
  server.stderr?.on('data', (piece) => (output += piece))

  let url: string
  try {
    url = await servingAt(server, () => output)
  } catch (e) {
    server.kill()
    throw e
  }
  return {
    url,
    stop: () =>
      new Promise((done) => {
        if (server.exitCode !== null) return done()
        server.once('exit', () => done())
        server.kill()
      }),
  }
}
