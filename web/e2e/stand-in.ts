// Starts a program a test needs beside it, a stand-in or nektar-server itself, and stops it again.
// Each picks a free port and says on its standard output where it answers.
import { spawn } from 'node:child_process'

const READY_WITHIN_MS = 10_000
/** one asked to stop that is still there after this is killed */
const GONE_WITHIN_MS = 5_000

export interface Running {
  url: string
  stop(): Promise<void>
  /** all it has printed so far */
  printed(): string
}

interface Options {
  env?: NodeJS.ProcessEnv
  cwd?: string
  /** its address, from what it said */
  address?: (said: string) => string
}

/**
 * Starts `command`, and answers once it has said where it answers: what the first group of
 * `announced` matches, in what it prints. One that can't be started, exits, or says nothing in
 * time is stopped, and the error thrown has all it printed.
 */
export async function startStandIn(
  command: string,
  args: string[],
  announced: RegExp,
  { env, cwd, address = (said) => said }: Options = {},
): Promise<Running> {
  const child = spawn(command, args, { env, cwd, stdio: ['ignore', 'pipe', 'pipe'] })
  let output = ''
  const stop = () =>
    new Promise<void>((done) => {
      const gone = child.exitCode !== null || child.signalCode !== null
      if (gone || child.pid === undefined) return done()
      const timer = setTimeout(() => child.kill('SIGKILL'), GONE_WITHIN_MS)
      child.once('exit', () => {
        clearTimeout(timer)
        done()
      })
      child.kill()
    })
  try {
    const said = await new Promise<string>((found, failed) => {
      const fail = (why: string) => {
        clearTimeout(timer)
        failed(new Error(`${command} ${why}. It printed:\n${output || '(nothing)'}`))
      }
      const timer = setTimeout(
        () => fail(`didn't say where it answers within ${READY_WITHIN_MS} ms`),
        READY_WITHIN_MS,
      )
      child.stdout.on('data', (piece) => {
        output += piece
        const match = announced.exec(output)?.[1]
        if (match === undefined) return
        clearTimeout(timer)
        found(match)
      })
      child.stderr.on('data', (piece) => (output += piece))
      child.once('error', (error) => fail(`couldn't be started (${error.message})`))
      // ('close', not 'exit': all it printed has been read by then)
      child.once('close', (code, signal) => fail(`exited (${signal ?? `code ${code}`})`))
    })
    return { url: address(said), stop, printed: () => output }
  } catch (error) {
    await stop()
    throw error
  }
}

/** Runs `use` with what is `starting`, and stops that afterwards, whether or not `use` failed:
 * another it needs may not have started. */
export async function whileRunning<T extends { stop(): Promise<void> }>(
  starting: Promise<T>,
  use: (running: T) => Promise<void>,
) {
  const running = await starting
  try {
    await use(running)
  } finally {
    await running.stop()
  }
}
