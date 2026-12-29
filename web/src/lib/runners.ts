// The model runners, as the page names them.
import type { Runner } from './api'
import type { ServeState } from './server-types'

export interface RunnerInfo {
  /** the runner's own name */
  name: string
  /** its server's processes, as the Monitor samples them; none for an API elsewhere */
  process: string | null
  /** what the processes' CPU leaves out: the work done elsewhere */
  offloaded: string
}

const RUNNERS: Record<Runner, RunnerInfo> = {
  flm: { name: 'FastFlowLM', process: 'flm', offloaded: 'Work on the NPU does not count as CPU' },
  'llama.cpp': {
    name: 'llama.cpp',
    process: 'llama-server',
    offloaded: 'Work on the GPU does not count as CPU',
  },
  remote: { name: 'remote API', process: null, offloaded: 'It runs on another machine' },
}

/** A runner's names; FastFlowLM's when none is given, as before there were two. */
export const runnerInfo = (runner?: Runner | null): RunnerInfo => RUNNERS[runner ?? 'flm']

const SERVE_STATES: Record<ServeState, string> = {
  starting: 'Starting…',
  running: 'Running, started by Nektar',
  external: 'Running, started outside Nektar',
  failed: 'Stopped with an error',
  stopped: 'Not running',
}

/** How a runner's server is, in words, for its card in Settings. */
export const serveStateText = (state?: ServeState): string => SERVE_STATES[state ?? 'stopped']

/** Nektar started the server that runs, or is starting one: it can start it again. */
export const owns = (state?: ServeState): boolean => state === 'running' || state === 'starting'
