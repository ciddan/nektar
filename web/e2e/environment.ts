// The environment every server under test is started in, nektar-server's own and the desktop app's:
// nothing of the developer's reaches it, and it reaches nothing outside this machine.

/** Where nothing answers: port 9 is discard's, which nobody runs. */
const NOWHERE = '127.0.0.1:9'

/** The stand-ins a test has for what is outside: without one, there is nothing in its place. */
interface StandIns {
  /** the stand-in FLM's address, which answers for DuckDuckGo too */
  flmUrl: string
  hfUrl?: string
  runpodUrl?: string
  /** the package registries' */
  registry?: string
  /** a script to run in Podman's place */
  podman?: string
}

export function safeEnvironment({
  flmUrl,
  hfUrl,
  runpodUrl,
  registry,
  podman = '',
}: StandIns): NodeJS.ProcessEnv {
  const registries = registry || `https://${NOWHERE}`
  return {
    // the developer's own NEKTAR_* settings and Hugging Face token must not reach the server
    ...Object.fromEntries(
      Object.entries(process.env).filter(
        ([name]) => !name.startsWith('NEKTAR_') && name !== 'HF_TOKEN',
      ),
    ),
    // never the real Hugging Face
    NEKTAR_HF_URL: hfUrl || `http://${NOWHERE}`,
    // nor the real RunPod, where a pod costs money
    NEKTAR_RUNPOD_URL: runpodUrl || `http://${NOWHERE}/v2`,
    // nor the real DuckDuckGo: the stand-in FLM answers with its bot check
    NEKTAR_DUCKDUCKGO: flmUrl + '/duckduckgo',
    // nor the machine's own Podman: the stand-in, or none
    NEKTAR_PODMAN: podman,
    // nor the real package registries
    NEKTAR_NPM_REGISTRY: registries + '/npm/',
    NEKTAR_JSR_URL: registries + '/jsr/',
    NEKTAR_JSR_NPM_REGISTRY: registries + '/jsr-npm/',
    NEKTAR_PYPI_INDEX: registries + '/pypi/simple',
  }
}
