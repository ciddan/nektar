// Speech in the page: one player, for a reply read aloud. It plays Nektar's speech as it comes,
// raw 16-bit mono PCM at 24 kHz, from either route: `POST /v1/audio/speech` for a reply's text
// (the speaker button), or `GET /v1/audio/speech/{id}` for a reply read as it's written (a chat
// that reads aloud). Each part is scheduled where the last one ends, so the audio has no gaps.
//
// The server makes the audio just ahead of the listener (Settings → Speech's "Made ahead"), so the
// player reads the stream as it comes and queues all of it: no timer stands between it and its
// audio, as timers of a page that isn't shown are slowed. Stopping hangs up, which stops Kokoro
// too. One thing plays at a time: playing another reply stops the one before.
import * as speechApi from './speech-api'
import { RequestError } from './http'
import { readPcm } from './pcm'
import { errorMessage } from './util'

const SAMPLE_RATE = 24_000
/** How far ahead the first part is put, so it starts whole. */
const LEAD_S = 0.05

export const speaking = $state({
  /** the reply being read, by its message id */
  message: null as string | null,
  /** the audio hasn't begun yet */
  waiting: false,
  /** why the last reply couldn't be read, and which it was */
  error: '',
  errorFor: null as string | null,
})

let context: AudioContext | null = null
let playing: AbortController | null = null
let sources: AudioBufferSourceNode[] = []

/** Makes the page's audio ready to play. Browsers let a page start audio only from a click or a
 * key, so a click that will lead to audio calls this first, as reading aloud a reply that hasn't
 * been written yet does. */
export function unlock() {
  context ??= new AudioContext()
  if (context.state === 'suspended') void context.resume()
}

/** Stops what's being read. */
export function stopSpeaking() {
  playing?.abort()
  playing = null
  for (const source of sources) source.stop()
  sources = []
  speaking.message = null
  speaking.waiting = false
}

/** Reads reply `message`'s text aloud, in Settings → Speech's voice. */
export const readAloud = (message: string, text: string) =>
  play(message, (signal) => speechApi.speakStream(text, signal))

/** Plays the audio of a reply being read as it's written, from its speech session `id`. A
 * session that has gone (played elsewhere, or left too long) says nothing. */
export const playSession = (message: string, id: string) =>
  play(message, (signal) => speechApi.speechSession(id, signal), true)

async function play(
  message: string,
  open: (signal: AbortSignal) => Promise<Response>,
  quietIfGone = false,
) {
  stopSpeaking()
  unlock()
  const audio = context!
  const controller = new AbortController()
  playing = controller
  speaking.message = message
  speaking.waiting = true
  speaking.error = ''
  speaking.errorFor = null
  try {
    const response = await open(controller.signal)
    const reader = response.body!.getReader()
    let at = audio.currentTime + LEAD_S
    let left: number | null = null
    for (;;) {
      const { done, value } = await reader.read()
      if (done || controller.signal.aborted) break
      const read = readPcm(value, left)
      left = read.left
      if (!read.samples.length) continue
      const buffer = audio.createBuffer(1, read.samples.length, SAMPLE_RATE)
      buffer.copyToChannel(read.samples, 0)
      const source = audio.createBufferSource()
      source.buffer = buffer
      source.connect(audio.destination)
      at = Math.max(at, audio.currentTime + LEAD_S)
      source.start(at)
      at += buffer.duration
      sources.push(source)
      source.addEventListener('ended', () => (sources = sources.filter((s) => s !== source)), {
        once: true,
      })
      speaking.waiting = false
    }
    const last = sources.at(-1)
    if (last) await ended(last, controller.signal)
  } catch (e) {
    if (controller.signal.aborted) return
    const gone = e instanceof RequestError && e.status === 404
    if (!(quietIfGone && gone)) {
      speaking.error = errorMessage(e)
      speaking.errorFor = message
    }
  } finally {
    if (playing === controller) {
      playing = null
      speaking.message = null
      speaking.waiting = false
    }
  }
}

/** Waits until `source` has played, or `signal` aborts. */
function ended(source: AudioBufferSourceNode, signal: AbortSignal): Promise<void> {
  return new Promise((done) => {
    source.addEventListener('ended', () => done(), { once: true })
    signal.addEventListener('abort', () => done(), { once: true })
  })
}
