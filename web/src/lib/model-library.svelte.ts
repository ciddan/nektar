import * as api from './api'
import { refresh } from './engine.svelte'

export const library = $state({
  data: null as api.ModelLibrary | null,
  loading: false,
  error: '',
  pull: null as api.ModelPull | null,
  working: false,
  actionError: '',
})

export function isActive(pull: api.ModelPull | null) {
  return (
    pull?.phase === 'downloading' || pull?.phase === 'verifying' || pull?.phase === 'cancelling'
  )
}

export function pullPercent(pull: api.ModelPull) {
  return pull.bytes_total
    ? Math.min(99, Math.floor((100 * pull.bytes_done) / pull.bytes_total))
    : null
}

let loading: Promise<void> | null = null
let source: EventSource | null = null

export function loadLibrary(): Promise<void> {
  loading ??= (async () => {
    library.loading = true
    library.error = ''
    try {
      library.data = await api.modelLibrary()
      const current = library.data.pull
      if (current && !isActive(library.pull) && !library.working && current.id !== library.pull?.id)
        watch(current)
    } catch (e) {
      library.error = e instanceof Error ? e.message : String(e)
    }
  })().finally(() => {
    loading = null
    library.loading = false
  })
  return loading
}

export async function resumePull() {
  try {
    const pull = await api.currentPull()
    if (!library.pull && pull) watch(pull)
  } catch {
    // The catalog shows the connection error if the user opens Models.
  }
}

function watch(pull: api.ModelPull) {
  source?.close()
  source = null
  library.pull = pull
  if (!isActive(pull)) return

  const stream = api.pullEvents(pull.id)
  source = stream
  stream.addEventListener('message', async (event) => {
    if (source !== stream) return
    const next = JSON.parse(event.data) as api.ModelPull
    library.pull = next
    if (isActive(next)) return
    stream.close()
    source = null
    await loading
    if (library.data) void loadLibrary()
    void refresh(true)
  })
  stream.addEventListener('error', async () => {
    try {
      const current = await api.currentPull()
      if (source !== stream) return
      if (current && (current.id !== pull.id || !isActive(current))) {
        watch(current)
        await loading
        if (library.data) void loadLibrary()
        void refresh(true)
      } else if (!current) {
        stream.close()
        source = null
        library.pull = null
        library.actionError =
          'The download is no longer available. Refresh the catalog to check the model.'
      }
    } catch {
      // EventSource retries when the local server connection returns.
    }
  })
}

export async function download(model: string) {
  library.working = true
  library.actionError = ''
  try {
    watch(await api.beginPull(model))
  } catch (e) {
    library.actionError = e instanceof Error ? e.message : String(e)
    const current = await api.currentPull().catch(() => null)
    if (current && isActive(current)) watch(current)
  } finally {
    library.working = false
  }
}

export async function stopPull(id: string) {
  library.working = true
  library.actionError = ''
  try {
    await api.cancelPull(id)
  } catch (e) {
    library.actionError = e instanceof Error ? e.message : String(e)
  } finally {
    library.working = false
  }
}
