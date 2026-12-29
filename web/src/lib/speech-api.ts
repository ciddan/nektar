// Text said aloud, by Kokoro.
import { getJson, request } from './http'
import type { Voices } from './server-types'

export const speechVoices = () => getJson<Voices>('/v1/audio/voices')

/** `text` said in `voice` at `speed`, as a WAV file. */
export const speak = async (text: string, voice: string, speed: number): Promise<Blob> =>
  (
    await request('/v1/audio/speech', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input: text, voice, speed, response_format: 'wav' }),
    })
  ).blob()

/** `text` said in Settings → Speech's voice, raw 16-bit mono PCM at 24 kHz, as it's made. */
export const speakStream = (text: string, signal: AbortSignal): Promise<Response> =>
  request('/v1/audio/speech', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ input: text, response_format: 'pcm' }),
    signal,
  })

/** A reply's audio as it's read while it's written, from its speech session. */
export const speechSession = (id: string, signal: AbortSignal): Promise<Response> =>
  request(`/v1/audio/speech/${encodeURIComponent(id)}`, { signal })
