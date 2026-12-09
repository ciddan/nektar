// Build the server, the stand-in `flm` command and the stand-in NVML library for the browser
// tests.
import { execFileSync } from 'node:child_process'
import { REPO } from './backend'

export default function globalSetup() {
  execFileSync(
    'cargo',
    ['build', '--quiet', '-p', 'fake-flm', '-p', 'fake-nvml', '-p', 'nektar-server'],
    {
      cwd: REPO,
      stdio: 'inherit',
    },
  )
}
