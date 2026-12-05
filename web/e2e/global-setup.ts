// Before the browser tests: build the Rust server when the tests run against it.
import { execFileSync } from 'node:child_process'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { SERVER } from './backend'

export default function globalSetup() {
  if (SERVER !== 'rust') return
  const repo = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
  execFileSync('cargo', ['build', '--quiet', '-p', 'nektar-server'], {
    cwd: repo,
    stdio: 'inherit',
  })
}
