// Build the server, the stand-in `flm` command and the stand-in NVML library for the browser
// tests. CI builds them beforehand, with the Rust tests' own features so no dependency is
// compiled twice, and says so with NEKTAR_E2E_PREBUILT.
import { execFileSync } from 'node:child_process'
import { REPO } from './backend'

export default function globalSetup() {
  if (process.env.NEKTAR_E2E_PREBUILT) return
  execFileSync(
    'cargo',
    ['build', '--quiet', '-p', 'fake-flm', '-p', 'fake-nvml', '-p', 'nektar-server'],
    {
      cwd: REPO,
      stdio: 'inherit',
    },
  )
}
