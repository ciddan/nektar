// Before the browser tests: build the stand-in `flm` command, and the Rust server when the tests
// run against it.
import { execFileSync } from 'node:child_process'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { SERVER } from './backend'

export default function globalSetup() {
  const repo = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
  const packages =
    SERVER === 'rust' ? ['-p', 'fake-flm', '-p', 'nektar-server'] : ['-p', 'fake-flm']
  execFileSync('cargo', ['build', '--quiet', ...packages], {
    cwd: repo,
    stdio: 'inherit',
  })
}
