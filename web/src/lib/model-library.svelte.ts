import * as api from './api'
import { refresh } from './engine.svelte'
import { settings } from './settings.svelte'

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
    ? Math.min(100, Math.floor((100 * pull.bytes_done) / pull.bytes_total))
    : null
}

let loading: Promise<void> | null = null
/** the download being followed: aborted to stop following it */
let following: AbortController | null = null

export function loadLibrary(fresh = false): Promise<void> {
  if (fresh && loading) return loading.then(() => loadLibrary(true))
  loading ??= (async () => {
    library.loading = true
    library.error = ''
    try {
      library.data = await api.modelLibrary(fresh)
      const current = library.data.pull
      if (!current && !isActive(library.pull) && !library.working) library.pull = null
      if (current && !isActive(library.pull) && !library.working && current.id !== library.pull?.id)
        watch(current)
      const last = library.pull
      if (
        last &&
        (last.phase === 'unconfirmed' || last.phase === 'incompatible') &&
        !library.data.cli_error
      ) {
        const model = library.data.models.find((m) => m.tag === last.model)
        if (model?.availability_error) {
          library.pull = {
            ...last,
            phase: 'incompatible',
            message: model.availability_error,
          }
        } else if (model?.installed) {
          library.pull = { ...last, phase: 'done', message: null }
        } else if (last.phase === 'unconfirmed') {
          library.pull = {
            ...last,
            phase: 'failed',
            message: 'FastFlowLM did not report this model as ready.',
          }
        } else {
          library.pull = null
        }
      }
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
  following?.abort()
  following = null
  library.pull = pull
  if (!isActive(pull)) return

  const controller = new AbortController()
  following = controller
  void api.followPull(pull.id, controller.signal, {
    async event(next) {
      library.pull = next
      if (isActive(next)) return
      controller.abort()
      following = null
      await loading
      if (library.data) void loadLibrary()
      void refresh(true)
    },
    async dropped() {
      try {
        const current = await api.currentPull()
        if (following !== controller) return
        if (current && (current.id !== pull.id || !isActive(current))) {
          watch(current)
          await loading
          if (library.data) void loadLibrary()
          void refresh(true)
        } else if (!current) {
          controller.abort()
          following = null
          library.pull = null
          library.actionError =
            'The download is no longer available. Refresh the catalog to check the model.'
        }
      } catch {
        // The stream is read again when the local server connection returns.
      }
    },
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

export async function remove(model: string, preview: api.ModelRemoval) {
  library.working = true
  try {
    const { affected } = await api.removeModel(model, preview)
    if (settings.model && affected.includes(settings.model)) settings.model = null
    if (library.pull && affected.includes(library.pull.model)) library.pull = null
  } finally {
    await Promise.all([loadLibrary(true), refresh(true)])
    library.working = false
  }
}
