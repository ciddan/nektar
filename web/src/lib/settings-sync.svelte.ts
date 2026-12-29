// Keeps the page's settings and the server's in step. The server has one value for every page
// and device, so a page sends only the settings it changed, and reads them again when its window
// is back in front: a page open since the morning neither puts back a limit changed on the phone
// since, nor goes on showing the old one. What is unsent, and what a read may change, is worked
// out in settings-sync.ts.
import { tick } from 'svelte'
import { fromStored, settings, type Settings } from './settings.svelte'
import { SettingsSync } from './settings-sync'
import { getSettings, patchSettings } from './store-api'
import { queueWrite } from './store-writes.svelte'
import { latest } from './util'

/** every setting's writes go one after another, a later one in place of one still waiting */
const QUEUE = 'settings'

/** the settings watched, once `watchSettings` has begun */
let sync: SettingsSync<Settings> | undefined
/** the settings were to be read again while a change made here was unsaved: once it is saved */
let readOnceSaved = false
const reads = latest()

/** Saves each change to the settings as it is made, from now on, and shows the theme chosen. */
export function watchSettings() {
  const watched = new SettingsSync<Settings>($state.snapshot(settings))
  sync = watched
  return $effect.root(() => {
    $effect(() => {
      const current = $state.snapshot(settings)
      document.documentElement.dataset.theme = current.theme
      const changed = watched.changed(current)
      if (!changed.length) return
      // a slider sends once it rests
      const delay = changed.every((key) => key === 'temp' || key === 'maxTok') ? 250 : 0
      queueWrite(
        QUEUE,
        { label: 'settings', run: () => save(watched) },
        {
          delay,
          replace: true,
        },
      )
    })
  })
}

/** Sends every setting changed here that the server doesn't have yet: those of a write this one
 * replaced, or of one that failed, with them. */
async function save(watched: SettingsSync<Settings>) {
  const sent = watched.unsent()
  if (!sent) return
  await patchSettings(sent.values)
  watched.saved(sent)
  if (readOnceSaved) void reloadSettings()
}

/**
 * Reads the settings again, as another page may have changed them: when the window is back in
 * front. While a change made here waits or is on its way, the server's copy may be older than it:
 * they are read once it is saved. And a setting changed here while the read was on its way stays as
 * it is.
 */
export async function reloadSettings() {
  const watched = sync
  if (!watched) return
  readOnceSaved = watched.pending
  if (readOnceSaved) return
  const newest = reads.next()
  const began = watched.mark
  const stored = await getSettings().catch(() => null)
  if (!stored || !newest()) return
  // a change made just now is seen first, so that it isn't taken for the server's older value
  await tick()
  Object.assign(settings, watched.loaded(fromStored(stored), began))
}
