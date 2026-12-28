// Settings' sections as its overview shows them: a tile each, with how it stands and what it's
// set to, that opens its card in a drawer. A section is there when its card has something to
// show, as each card itself decides.
import { inApp } from './desktop'
import { clientApps } from './client-apps.svelte'
import { diskUse } from './disk-use.svelte'
import { chosen, modelName } from './engine.svelte'
import { flmServe } from './flm-serve.svelte'
import { DEFAULT_VOICE, kokoroServe, kokoroText } from './kokoro-serve.svelte'
import { hasLlamaCard, llamaServe, llamaText } from './llama-serve.svelte'
import { isRemote } from './mascot/palette'
import { memories } from './memories.svelte'
import { levelName } from './reasoning'
import { remoteApi, remoteText } from './remote-api.svelte'
import { serveStateText } from './runners'
import { runpod, runpodReady, runpodText } from './runpod.svelte'
import { sandbox, sandboxState } from './sandbox.svelte'
import type { ServeState } from './server-types'
import { settings, spokenTime } from './settings.svelte'
import { telemetry, telemetryText } from './telemetry.svelte'
import { byteSize, nf, pretty } from './util'
import { webProviders, webSearchText } from './web-providers.svelte'

/** how a section stands: working, off or not set up, or needing a look */
export type Health = 'ok' | 'off' | 'problem'

export interface Section {
  /** its card's id, and its address: `#settings/<id>` */
  id: string
  group: string
  title: string
  /** none for a section that has no state of its own, only choices */
  health?: Health
  /** how it stands, in a line */
  text: string
  /** what it's set to, in a quieter line */
  detail: string
}

const onOff = (on: boolean) => (on ? 'on' : 'off')
const days = (n: number) => (n === 1 ? '1 day' : `${n} days`)

const serveHealth = (state?: ServeState): Health => {
  if (state === 'running' || state === 'external') return 'ok'
  return state === 'failed' ? 'problem' : 'off'
}

function general(): Section {
  const shows = isRemote() ? 'Nektar on another machine' : "this computer's Nektar"
  return {
    id: 'general',
    group: 'Chat',
    title: 'General',
    text: `${settings.theme === 'dark' ? 'Dark' : 'Light'} · hummingbird ${settings.mascot ? 'shown' : 'hidden'}`,
    detail: [inApp && `Shows ${shows}`, `Bin kept ${days(settings.binDays)}`]
      .filter(Boolean)
      .join(' · '),
  }
}

function chatModel(): Section {
  return {
    id: 'model',
    group: 'Chat',
    title: 'Model',
    health: settings.model ? undefined : 'problem',
    text: settings.model ? modelName(settings.model) : 'No model chosen',
    detail: `Reasoning ${levelName(settings.reasoning, chosen()?.reasoning)} · auto-compaction ${onOff(settings.autoCompact)}`,
  }
}

function memoriesSection(): Section {
  const { list, waiting, loaded, error } = memories
  let text = `${nf(list.length)} ${list.length === 1 ? 'memory' : 'memories'}`
  if (!loaded) text = error ? "Couldn't be read" : 'Reading…'
  let detail = 'What the model keeps between chats'
  if (!settings.memories) detail = 'Off: no chat is given them'
  if (waiting.length)
    detail = `${nf(waiting.length)} ${waiting.length === 1 ? 'waits' : 'wait'} for you`
  return {
    id: 'memories',
    group: 'Chat',
    title: 'Memories',
    health: error || waiting.length ? 'problem' : undefined,
    text,
    detail,
  }
}

function diskUseSection(): Section {
  const shown = diskUse.shown
  if (!shown)
    return {
      id: 'disk-use',
      group: 'Chat',
      title: 'Disk use',
      health: diskUse.error ? 'problem' : undefined,
      text: diskUse.error ? "Couldn't be measured" : 'Measuring…',
      detail: '',
    }
  const count = shown.chats.length
  return {
    id: 'disk-use',
    group: 'Chat',
    title: 'Disk use',
    text: `${byteSize(shown.total)} in all`,
    detail: `${nf(count)} ${count === 1 ? 'chat' : 'chats'} · models ${byteSize(shown.parts.models)}`,
  }
}

function webSearch(): Section | null {
  const status = webProviders.status
  if (!status) return null
  const failed = status.last?.unresponsive.length ?? 0
  let detail = ''
  if (status.duckduckgo.paused) detail = 'DuckDuckGo is left alone after its bot check'
  else if (failed) detail = `${failed} didn't answer the last search`
  return {
    id: 'web-search',
    group: 'Tools',
    title: 'Web search',
    health: status.using ? 'ok' : 'problem',
    text: webSearchText(status),
    detail,
  }
}

function advancedTools(): Section {
  const shown = sandboxState()
  let health: Health = 'off'
  let text = shown.text
  if (!settings.advancedTools) text = 'Off'
  // on by default: without Podman, off rather than a problem
  else if (sandbox.status?.podman === false) text = 'Needs Podman'
  else if (shown.ok) health = 'ok'
  else if (!sandbox.status?.building) health = 'problem'
  return {
    id: 'advanced-tools',
    group: 'Tools',
    title: 'Running code',
    health,
    text,
    detail: `${nf(settings.codeRuns)} runs an answer · ${spokenTime(settings.codeTime)} and ${nf(settings.codeMemory)} GB a run`,
  }
}

function documentsSection(): Section {
  return {
    id: 'documents',
    group: 'Tools',
    title: 'Documents',
    text: `${nf(settings.documentReads)} searches and reads an answer`,
    detail: `${nf(settings.documentsReadChars)} characters a read · ${nf(settings.documentFiles)} files a document`,
  }
}

function remoteApiSection(): Section | null {
  const remote = remoteApi.status
  if (!remote) return null
  let health: Health = 'ok'
  if (!remote.name) health = 'off'
  else if (remote.error) health = 'problem'
  let detail = 'An OpenAI-compatible API elsewhere'
  if (remote.name) detail = remote.has_key || remote.key_from_env ? 'Key saved' : 'No key'
  return {
    id: 'remote-api',
    group: 'Runners',
    title: 'Remote API',
    health,
    text: remoteText(),
    detail,
  }
}

function flm(): Section | null {
  const serve = flmServe.status
  if (!serve?.available) return null
  const { start, model } = serve.settings
  const detail = [
    start ? 'Starts with Nektar' : "Doesn't start with Nektar",
    model && `loads ${pretty(model)}`,
  ]
  return {
    id: 'flm-serve',
    group: 'Runners',
    title: 'flm serve',
    health: serveHealth(serve.state),
    text: serveStateText(serve.state),
    detail: detail.filter(Boolean).join(' · '),
  }
}

function llama(): Section | null {
  const router = llamaServe.status
  if (!router || !hasLlamaCard()) return null
  let detail = `Uses the one at ${router.url ?? 'its address'}`
  if (router.available)
    detail = router.settings.start ? 'Starts with Nektar' : "Doesn't start with Nektar"
  return {
    id: 'llama-serve',
    group: 'Runners',
    title: 'llama.cpp',
    health: llamaServe.busy ? 'off' : serveHealth(router.state),
    text: llamaText(),
    detail,
  }
}

function speech(): Section | null {
  const kokoro = kokoroServe.status
  if (!kokoro) return null
  const voice = `${kokoro.settings.voice ?? DEFAULT_VOICE} at ${kokoro.settings.speed}×`
  let detail = `Kokoro at ${kokoro.url ?? 'its address'} · ${voice}`
  if (kokoro.available)
    detail = kokoro.settings.command
      ? `${kokoro.settings.start ? 'Starts with Nektar' : "Doesn't start with Nektar"} · ${voice}`
      : 'Reads replies aloud with Kokoro, on the CPU'
  if (!kokoro.available && !kokoro.url) detail = 'Reads replies aloud with Kokoro, on the CPU'
  return {
    id: 'speech',
    group: 'Runners',
    title: 'Speech',
    health: kokoroServe.busy ? 'off' : serveHealth(kokoro.state),
    text: kokoro.available || kokoro.url ? kokoroText() : 'Off',
    detail,
  }
}

function comfyui(): Section | null {
  const router = llamaServe.status
  if (!router) return null
  const address = router.settings.comfyui
  if (!address)
    return {
      id: 'comfyui',
      group: 'Pictures',
      title: 'ComfyUI',
      health: 'off',
      text: 'Not set up',
      detail: "Nektar's skills make pictures with it",
    }
  return {
    id: 'comfyui',
    group: 'Pictures',
    title: 'ComfyUI',
    text: address,
    detail: router.settings.hand_over ? 'Hands the GPU over' : 'Shares the GPU side by side',
  }
}

function runpodSection(): Section | null {
  const status = runpod.status
  if (!status) return null
  let health: Health = runpodReady() ? 'ok' : 'off'
  if (status.error || runpod.account?.problems.length) health = 'problem'
  return {
    id: 'runpod',
    group: 'Pictures',
    title: 'RunPod',
    health,
    text: runpodText(),
    detail: status.has_key
      ? `Asks before a pod costs more than $${nf(status.settings.cap_usd)}`
      : 'Rents a GPU to train LoRAs on',
  }
}

function apps(): Section | null {
  const list = clientApps.list
  if (!list) return null
  const count = list.length
  return {
    id: 'apps',
    group: 'Access',
    title: 'Apps',
    text: count
      ? `${count} ${count === 1 ? 'app' : 'apps'}: ${list.map((a) => a.name).join(', ')}`
      : 'None yet',
    detail: 'Keys for programs such as Loom, and for the API from another machine',
  }
}

function telemetrySection(): Section | null {
  const status = telemetry.status
  if (!status) return null
  let health: Health = status.sending ? 'ok' : 'off'
  if (status.error) health = 'problem'
  return {
    id: 'telemetry',
    group: 'Server',
    title: 'Telemetry',
    health,
    text: telemetryText(status),
    detail: status.changed
      ? 'Changed in the config file: restart to apply'
      : 'Set in the config file',
  }
}

/** The sections there are now, in the overview's order. */
export function settingsSections(): Section[] {
  return [
    general(),
    chatModel(),
    memoriesSection(),
    diskUseSection(),
    webSearch(),
    advancedTools(),
    documentsSection(),
    remoteApiSection(),
    flm(),
    llama(),
    speech(),
    comfyui(),
    runpodSection(),
    apps(),
    telemetrySection(),
  ].filter((section) => section !== null)
}
