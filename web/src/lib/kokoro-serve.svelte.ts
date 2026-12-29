// Speech: Kokoro as Nektar runs it, or one it uses as it is, and the voice it speaks in. A change
// to the thread count starts it again; turning it off stops it.
import * as api from './api'
import { serveStateText } from './runners'
import { errorMessage } from './util'

export const kokoroServe = $state({
  /** null until the server answers, or when it doesn't */
  status: null as api.KokoroServeStatus | null,
  /** Kokoro's voices, once it has listed them */
  voices: [] as string[],
  /** a save, start or restart is under way */
  busy: false,
  /** why the last save or restart failed */
  error: '',
})

/** Where Kokoro stands, in words. */
export function kokoroText(): string {
  const kokoro = kokoroServe.status
  if (kokoroServe.busy) return 'Applying…'
  if (kokoro?.state === 'external' && !kokoro.available) return 'Started outside Nektar'
  if (kokoro?.available && !kokoro.settings.command) return 'Not set up'
  return serveStateText(kokoro?.state)
}

/** Kokoro answers, here or elsewhere. */
export const kokoroAnswers = (): boolean =>
  kokoroServe.status?.state === 'running' || kokoroServe.status?.state === 'external'

/** Whether Nektar can read aloud: Kokoro is set up, started elsewhere or with a command to start
 * it. One that has stopped says why when asked. */
export const speechSetUp = (): boolean => {
  const kokoro = kokoroServe.status
  if (!kokoro) return false
  return kokoro.state === 'external' || (kokoro.available && !!kokoro.settings.command)
}

/** The voice when neither a request nor the settings name one, as the server has it. */
export const DEFAULT_VOICE = 'af_nicole'

let checking: ReturnType<typeof setTimeout> | null = null

export async function loadKokoroServe() {
  try {
    kokoroServe.status = await api.kokoroServeStatus()
  } catch {
    kokoroServe.status = null
    return
  }
  followStart()
  if (kokoroAnswers() && !kokoroServe.voices.length) void loadVoices()
}

async function loadVoices() {
  try {
    kokoroServe.voices = (await api.speechVoices()).voices.map((v) => v.id)
  } catch {
    kokoroServe.voices = []
  }
}

/** While Kokoro starts, checks on it every second, until it answers or fails. */
function followStart() {
  if (checking || kokoroServe.status?.state !== 'starting') return
  checking = setTimeout(async () => {
    checking = null
    await loadKokoroServe()
  }, 1000)
}

async function apply(change: () => Promise<api.KokoroServeStatus>) {
  kokoroServe.busy = true
  try {
    kokoroServe.status = await change()
    kokoroServe.error = ''
  } catch (e) {
    kokoroServe.error = errorMessage(e)
    await loadKokoroServe()
  } finally {
    kokoroServe.busy = false
  }
  followStart()
}

/** Saves a change to the settings. */
export async function saveKokoroServe(change: Partial<api.KokoroServeSettings>) {
  const status = kokoroServe.status
  if (!status) return
  await apply(() => api.saveKokoroServeSettings({ ...status.settings, ...change }))
}

/** Starts Kokoro again with the saved settings and the config file's command, or starts it. */
export async function restartKokoroServe() {
  await apply(api.restartKokoroServe)
}

/** The sample a voice is tried with. */
const SAMPLE =
  'Rain had followed them from the coast. At the bridge, Mara stopped and listened: somewhere upstream, a dog was barking.'

let playing: HTMLAudioElement | null = null

/** Says the sample in `voice`, at `speed`. */
export async function trySample(voice: string, speed: number): Promise<void> {
  playing?.pause()
  const audio = new Audio(URL.createObjectURL(await api.speak(SAMPLE, voice, speed)))
  audio.addEventListener('ended', () => URL.revokeObjectURL(audio.src), { once: true })
  playing = audio
  await audio.play()
}
