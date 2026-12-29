import * as flmApi from './flm-models-api'
import type { ModelLibrary } from './flm-models-api'
import type { ModelPull, ModelRemoval } from './server-types'
import { refresh } from './engine.svelte'
import { isPulling, pullFollower } from './pulls'
import { settings } from './settings.svelte'
import { errorMessage } from './util'

export const library = $state({
  data: null as ModelLibrary | null,
  loading: false,
  error: '',
  pull: null as ModelPull | null,
  working: false,
  actionError: '',
})

let loading: Promise<void> | null = null

export function loadLibrary(fresh = false): Promise<void> {
  if (fresh && loading) return loading.then(() => loadLibrary(true))
  loading ??= (async () => {
    library.loading = true
    library.error = ''
    try {
      library.data = await flmApi.modelLibrary(fresh)
      const current = library.data.pull
      if (!current && !isPulling(library.pull) && !library.working) library.pull = null
      if (
        current &&
        !isPulling(library.pull) &&
        !library.working &&
        current.id !== library.pull?.id
      )
        void watch(current)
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
      library.error = errorMessage(e)
    }
  })().finally(() => {
    loading = null
    library.loading = false
  })
  return loading
}

export async function resumePull() {
  try {
    const pull = await flmApi.currentPull()
    if (!library.pull && pull) void watch(pull)
  } catch {
    // The catalog shows the connection error if the user opens Models.
  }
}

/** Shows a download, and follows it until it ends; then reads the models again. */
const watch = pullFollower<ModelPull>({
  path: flmApi.pullPath,
  current: flmApi.currentPull,
  show: (pull) => (library.pull = pull),
  async over() {
    await loading
    if (library.data) void loadLibrary()
    void refresh(true)
  },
  gone() {
    library.pull = null
    library.actionError =
      'The download is no longer available. Refresh the catalog to check the model.'
  },
})

export async function download(model: string) {
  library.working = true
  library.actionError = ''
  try {
    void watch(await flmApi.beginPull(model))
  } catch (e) {
    library.actionError = errorMessage(e)
    const current = await flmApi.currentPull().catch(() => null)
    if (current && isPulling(current)) void watch(current)
  } finally {
    library.working = false
  }
}

export async function stopPull(id: string) {
  library.working = true
  library.actionError = ''
  try {
    await flmApi.cancelPull(id)
  } catch (e) {
    library.actionError = errorMessage(e)
  } finally {
    library.working = false
  }
}

export async function remove(model: string, preview: ModelRemoval) {
  library.working = true
  try {
    const { affected } = await flmApi.removeModel(model, preview)
    if (settings.model && affected.includes(settings.model)) settings.model = null
    if (library.pull && affected.includes(library.pull.model)) library.pull = null
  } finally {
    await Promise.all([loadLibrary(true), refresh(true)])
    library.working = false
  }
}
