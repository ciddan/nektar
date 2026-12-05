// Build the server and the stand-in `flm` command for the browser tests.
import { execFileSync } from 'node:child_process'
import { REPO } from './backend'

export default function globalSetup() {
  execFileSync('cargo', ['build', '--quiet', '-p', 'fake-flm', '-p', 'nektar-server'], {
    cwd: REPO,
    stdio: 'inherit',
  })
}
