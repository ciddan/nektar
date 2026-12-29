// Speech: Kokoro as Nektar runs it, or one it uses as it is, and the voice it speaks in. A change
// to the thread count starts it again; turning it off stops it.
import * as serversApi from './servers-api'
import * as speechApi from './speech-api'
import type { KokoroServeStatus } from './server-types'
import { serveStateText } from './runners'
import { serveStore } from './serve-store'

export const kokoroServe = $state({
  /** null until the server answers, or when it doesn't */
  status: null as KokoroServeStatus | null,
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

const server = serveStore<KokoroServeStatus>(kokoroServe, {
  read: serversApi.kokoroServeStatus,
  send: serversApi.saveKokoroServeSettings,
  busy: (on) => (kokoroServe.busy = on),
  savesApply: true,
  loaded() {
    if (kokoroAnswers() && !kokoroServe.voices.length) void loadVoices()
  },
})

export const loadKokoroServe = server.load

/** Saves a change to the settings. */
export const saveKokoroServe = server.save

/** Starts Kokoro again with the saved settings and the config file's command, or starts it. */
export const restartKokoroServe = () => server.apply(serversApi.restartKokoroServe)

async function loadVoices() {
  try {
    kokoroServe.voices = (await speechApi.speechVoices()).voices.map((v) => v.id)
  } catch {
    kokoroServe.voices = []
  }
}

/** The sample a voice is tried with. */
const SAMPLE =
  'Rain had followed them from the coast. At the bridge, Mara stopped and listened: somewhere upstream, a dog was barking.'

let playing: HTMLAudioElement | null = null

/** Says the sample in `voice`, at `speed`. */
export async function trySample(voice: string, speed: number): Promise<void> {
  playing?.pause()
  const audio = new Audio(URL.createObjectURL(await speechApi.speak(SAMPLE, voice, speed)))
  audio.addEventListener('ended', () => URL.revokeObjectURL(audio.src), { once: true })
  playing = audio
  await audio.play()
}
