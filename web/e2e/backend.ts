// Starts nektar-server for one test. It serves the page from web/dist and runs the stand-in
// `flm` command. With --port 0, the server names its free port in the first line it prints.
import { mkdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { safeEnvironment } from './environment'
import { CATALOG } from './fake-flm'
import { startStandIn, type Running } from './stand-in'

export const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
/** a program cargo built */
const built = (name: string) => join(REPO, 'target', 'debug', name)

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

/** The stand-in llama.cpp router, on a free port; a model takes `loadTime` seconds to load. */
export const startFakeLlama = (loadTime = 0.3) =>
  startStandIn(
    built('fake-llama-server'),
    ['--port', '0', '--load-time', String(loadTime)],
    /fake llama-server on (http:\/\/\S+)\s/,
  )

/** The stand-in package registry (crates/nektar-server/tests/registry): npm's, JSR's and
 * PyPI's few packages, for the installs the stand-in podman makes with this machine's package
 * managers. Over https, as the registries are: `ca` is the certificate they are given to trust,
 * made in `certificates`. */
export async function startRegistry(certificates: string): Promise<Running & { ca: string }> {
  const command = join(REPO, 'crates', 'nektar-server', 'tests', 'registry')
  // it prints its port, a line of its own
  const registry = await startStandIn(command, [certificates], /^(\d+)\n/, {
    address: (port) => `https://127.0.0.1:${port}`,
  })
  return { ...registry, ca: join(certificates, 'ca.pem') }
}

/** The stand-in OpenAI-compatible API, on a free port; its key is `FAKE_OPENAI_KEY`. */
export const startFakeOpenAi = () =>
  startStandIn(built('fake-openai'), ['--port', '0'], /fake openai on (http:\/\/\S+)\s/)

/** The stand-in RunPod, on a free port; its key is `FAKE_RUNPOD_KEY`. A training is done once the
 * server has asked after it `looks` times. */
export const startFakeRunPod = (looks = 10) =>
  startStandIn(
    built('fake-runpod'),
    ['--port', '0', '--looks', String(looks)],
    /fake runpod on (http:\/\/\S+)\s/,
  )

/** The key the stand-in OpenAI-compatible API takes. */
export const FAKE_OPENAI_KEY = 'sk-fake-key'
/** the stand-in RunPod's key and template (crates/fake-flm/src/runpod.rs) */
export const FAKE_RUNPOD_KEY = 'rpa_fake_key'
export const FAKE_RUNPOD_TEMPLATE = 'fake1template'

/** The stand-in Hugging Face, serving the repositories in `root`, on a free port. With
 * `breakAfter`, each file's first transfer stops after that many bytes, and Nektar tries again a
 * second later. */
export function startFakeHf(root: string, breakAfter = 0, pace = 0): Promise<Running> {
  const args = ['--root', root, '--port', '0']
  if (breakAfter) args.push('--break-after', String(breakAfter))
  if (pace) args.push('--pace', String(pace))
  return startStandIn(built('fake-hf'), args, /fake hf on (http:\/\/\S+)\s/)
}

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

/** Starts the backend in front of `flmUrl`, its catalog files, config file and logs in `dir`.
 * With `startFlm`, it starts flm serve (the stand-in) there when nothing answers; with
 * `llamaUrl`, llama.cpp's models are listed beside FLM's; with `startLlama`, it starts the
 * stand-in router itself, as the desktop app starts llama-server; with `hfUrl`, it downloads
 * from that stand-in Hugging Face (without, from nowhere); with `nvidiaMemory`, it has an NVIDIA
 * card of that many bytes, through the stand-in NVML library; with `searx`, it searches through
 * the stand-in SearXNG beside `flmUrl`. */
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
): Promise<Running> {
  const { modelList, modelsDir } = writeCatalog(dir)
  if (startLlama) {
    const command = built('fake-llama-server')
    const settings = `[llama_server]\ncommand = "${command}"\nextra_args = "--load-time 0.3"\n`
    writeFileSync(join(dir, 'config.toml'), settings)
  }
  const env = safeEnvironment({
    flmUrl,
    hfUrl,
    runpodUrl,
    registry,
    podman: podman ? fakePodman(dir) : '',
  })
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
  env.NEKTAR_NVML = nvidiaMemory ? built('libfake_nvml.so') : ''
  env.FAKE_NVML_TOTAL = String(nvidiaMemory)
  // port 0: the system picks a free one, and the backend names it in its startup line
  const args = ['--port', '0', '--backend', flmUrl]
  args.push('--data-dir', join(dir, 'data'))
  args.push('--model-list', modelList, '--models-dir', modelsDir)
  args.push('--flm-bin', built('fake-flm-cli'))
  if (startFlm) args.push('--start-flm')
  if (startLlama) args.push('--start-llama')
  if (llamaUrl) args.push('--llama-url', llamaUrl)
  if (allowHost) args.push('--allow-host', allowHost)
  // "nektar: http://127.0.0.1:PORT  (...)"
  const says = /^nektar: (http:\/\/\S+)\s/m
  return startStandIn(built('nektar-server'), args, says, { cwd: REPO, env })
}
