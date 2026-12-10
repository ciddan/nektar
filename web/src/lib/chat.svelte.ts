// A chat turn: the request built from the conversation, the reply streamed into it.
import * as api from './api'
import type { ChatRequest, ToolCall } from './api'
import {
  COMPACT_AT,
  contextSize,
  cutFor,
  guessMessages,
  guessTokens,
  sentFrom,
  tokensUsed,
} from './context.svelte'
import {
  branchQuestion,
  keepCur,
  newConv,
  newMsg,
  refreshConversations,
  saveTurn,
  setReplyAside,
  store,
  summaryOf,
  type Conv,
  type Msg,
  type Stats,
  type WebStep,
} from './convs.svelte'
import { engine } from './engine.svelte'
import { getConversation } from './store-api'
import { afterAllWrites } from './store-writes.svelte'
import {
  TurnError,
  runningTurn,
  startTurn,
  stopTurn,
  turnEvents,
  type TurnEnd,
  type TurnEvent,
} from './turns-api'
import { findPrompt } from './prompts.svelte'
import {
  apiMsgs,
  SKILL_TOOL,
  skillExchange,
  skillsIn,
  skillText,
  withSystemPrompt,
} from './request'
import { settings } from './settings.svelte'
import { findSkill, skills, usableSkills, type Skill, type UsedSkill } from './skills.svelte'

export type Phase =
  | 'idle'
  | 'waiting'
  | 'loading'
  | 'reading'
  | 'thinking'
  | 'writing'
  | 'searching'
  | 'summarizing'
  | 'error'
  | 'stopped'

export const chat = $state({
  busy: false,
  /** the busy work is a reply, not only a summary of the earlier messages */
  replying: false,
  phase: 'idle' as Phase,
  /** while a reply streams: when it started, when the first token came, tokens counted */
  t0: 0,
  /** when the model's load began: after the wait for ComfyUI, if there was one */
  tLoad: 0,
  /** when the prompt reading began: t0, or the end of the model's load */
  tRead: 0,
  tFirst: 0,
  tokens: 0,
  /** why the earlier messages of a conversation couldn't be summarized when asked */
  compactFailed: null as { conv: string; message: string } | null,
})

let abort: AbortController | null = null

/** The phase before a model's load ends: the wait for ComfyUI to be done with the GPU, then the
 * load, whose start is noted. */
function loadPhase(state: 'waiting' | 'loading' | undefined): Phase {
  if (state === 'waiting') return 'waiting'
  chat.tLoad = performance.now()
  return 'loading'
}

/** A reply, or a summary, is being written in the open conversation. */
export const answeringHere = () => chat.busy && store.answering?.id === store.cur?.id

/** How many times one answer may search or open pages. */
const WEB_ROUNDS = 3
/** How many times one answer may call tools at all: the searches, and loading skills. */
const MAX_ROUNDS = WEB_ROUNDS + 3

const WEB_TOOLS = [
  {
    type: 'function',
    function: {
      name: 'search',
      description:
        'Search the web. Use it for recent facts, news, prices, versions, dates, or when you are not sure of something. Returns numbered results with title, link and snippet.',
      parameters: {
        type: 'object',
        properties: {
          query: {
            type: 'string',
            description: 'the search: a few words, in the language that fits best',
          },
        },
        required: ['query'],
      },
    },
  },
  {
    type: 'function',
    function: {
      name: 'open',
      description:
        'Read the text of a web page (cut to a few thousand characters). Use it on a link from the results when the snippet is not enough.',
      parameters: {
        type: 'object',
        properties: { url: { type: 'string', description: 'the link to read' } },
        required: ['url'],
      },
    },
  },
]

const webSystem = () =>
  `Today is ${new Date().toLocaleDateString('en-US', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' })}. ` +
  'You have two tools: search (a web search) and open (reads a page). Your memory is old and can be wrong: for people, projects, companies, products, numbers, dates, news or any fact worth checking, call search before answering, with a query you choose. Do not search for greetings, questions about yourself, calculations, creative writing or general explanations. ' +
  'Cite a source by its number in square brackets, for example [1], only if that number is among the results you received; with no results write no numbers. ' +
  "Always answer in the language of the user's last message, whatever language the search results are in."

/** The tool that loads a skill, naming the skills the model can choose from. */
const skillTool = (list: Skill[]) => ({
  type: 'function',
  function: {
    name: SKILL_TOOL,
    description:
      "Load a skill's instructions. Call it before answering when one of the skills fits the request, then follow what it says.",
    parameters: {
      type: 'object',
      properties: {
        name: { type: 'string', enum: list.map((s) => s.name.trim()), description: 'the skill' },
      },
      required: ['name'],
    },
  },
})

/** What the model is told of its skills: each one's name and when to use it. */
const skillsSystem = (list: Skill[]) =>
  'You have skills: instructions for particular kinds of tasks. When the request fits one of them, ' +
  `call ${SKILL_TOOL} with its name before you answer, and follow its instructions. Use a skill ` +
  'only when it fits; for anything else, answer as usual.\n\nSkills:\n' +
  list.map((s) => `- ${s.name.trim()}: ${s.description.trim() || 'no description'}`).join('\n')

/** Loads the skill a call names into the reply; answers what the model is given. */
function useSkill(call: { args: string }, a: Msg, loaded: UsedSkill[]): string {
  let name = ''
  try {
    name = String(JSON.parse(call.args || '{}').name ?? '').trim()
  } catch {
    // arguments that are not JSON: no skill is named
  }
  const sameName = (s: { name: string }) => s.name.trim().toLowerCase() === name.toLowerCase()
  if (loaded.some(sameName))
    return `The skill "${name}" is already loaded: follow its instructions.`
  const skill = usableSkills().find(sameName)
  if (!skill) {
    const names = usableSkills().map((s) => `"${s.name.trim()}"`)
    return `There is no skill named "${name}". The skills are ${names.join(', ')}.`
  }
  const used: UsedSkill = { name: skill.name.trim(), text: skill.text }
  a.skills = [...(a.skills ?? []), used]
  loaded.push(used)
  return skillText(used)
}

async function runWebTool(call: { name: string; args: string }, a: Msg, signal: AbortSignal) {
  let args: { query?: string; q?: string; url?: string } = {}
  try {
    args = JSON.parse(call.args || '{}')
  } catch {
    // arguments that are not JSON: the tool says what is missing
  }
  a.steps ??= []
  a.sources ??= []
  a.steps.push({
    kind: call.name === 'open' ? 'open' : 'search',
    q: String(args.query || args.q || ''),
    url: String(args.url || ''),
    state: 'run',
    results: [],
  })
  const step: WebStep = a.steps[a.steps.length - 1]!
  const sources = a.sources
  const cite = (url: string, title?: string) => {
    let n = sources.findIndex((x) => x.url === url) + 1
    if (!n) {
      sources.push({ url, title: title || url })
      n = sources.length
    }
    return n
  }
  const PAGE = { 'X-Nektar-UI': '1' }
  try {
    if (step.kind === 'search') {
      if (!step.q) throw new Error('empty search')
      const r = await fetch('/web/search?n=6&q=' + encodeURIComponent(step.q), {
        headers: PAGE,
        signal,
      })
      const d = await r.json()
      if (!r.ok) throw new Error(d.error || r.status)
      const lines = (
        d.results as { url: string; title: string; snippet: string; date?: string }[]
      ).map((x) => {
        const n = cite(x.url, x.title)
        step.results.push(n)
        return `[${n}] ${x.title}\n${x.url}${x.date ? ` (${x.date})` : ''}\n${x.snippet}`
      })
      step.state = 'ok'
      return (
        (d.answers?.length ? `Direct answer: ${d.answers.join(' ')}\n\n` : '') +
        (lines.length
          ? `Results for "${step.q}":\n\n${lines.join('\n\n')}`
          : `No results for "${step.q}".`)
      )
    }
    if (!/^https?:\/\//.test(step.url)) throw new Error('invalid link')
    const r = await fetch('/web/page?max=4000&url=' + encodeURIComponent(step.url), {
      headers: PAGE,
      signal,
    })
    const d = await r.json()
    if (!r.ok) throw new Error(d.error || r.status)
    const n = cite(d.url, d.title)
    step.results = [n]
    step.title = d.title
    step.state = 'ok'
    return `[${n}] ${d.title || ''}\n${d.url}\n\n${d.text}${d.truncated ? '\n[text cut]' : ''}`
  } catch (e) {
    if (signal.aborted) throw e
    step.state = 'err'
    step.err = e instanceof Error ? e.message : String(e)
    return `Error: ${step.err}`
  }
}

/** Where the summary goes in the system prompt. */
const SUMMARY_INTRO =
  'The earlier part of this conversation is no longer shown to you. This is a summary of it:'

const SUMMARIZE =
  'Summarize the conversation so far, so that it can go on without it. Keep what matters for ' +
  'going on: what the user wants and asked for, what was decided, and the facts, names, ' +
  'numbers, code, commands and file names involved, and what is still open. Write it as short ' +
  "notes in the conversation's language, with no introduction or comment."

/** Added when the conversation was summarized before. */
const SUMMARIZE_AGAIN = ' Include what the earlier summary says that still matters.'

/** Sent after a reply that was cut off, to have it go on. */
const CONTINUE =
  'Your last reply was cut off. Continue it from exactly where it stopped, without repeating anything.'

/** Where the skills loaded before a summary go in the system prompt. */
const SKILLS_INTRO =
  'These skills were loaded earlier in the conversation; keep following them where they apply:'

/** The system prompt a request is sent with: the conversation's own, and the summary of what
 * came before message `from`, with the skills loaded there. */
function systemText(cur: Conv, from: number): string {
  const prompt = findPrompt(cur.promptId)?.text.trim() ?? ''
  const summary = cur.messages[from]?.summary
  if (!summary) return prompt
  const earlier = skillsIn(cur.messages.slice(0, from))
  const carried = earlier.length
    ? SKILLS_INTRO + '\n\n' + earlier.map((s) => `## ${s.name}\n\n${s.text.trim()}`).join('\n\n')
    : ''
  return [prompt, SUMMARY_INTRO + '\n\n' + summary, carried].filter(Boolean).join('\n\n')
}

/**
 * Has the model summarize the messages before `cut`, with the summary already made of those
 * before them, and answers the new summary. The request begins as the conversation's last one
 * did, so the runner's cache of that prompt spares reading it again. Throws when it couldn't.
 */
async function writeSummary(
  cur: Conv,
  cut: number,
  model: string,
  size: number,
  signal: AbortSignal,
): Promise<string> {
  chat.phase = 'summarizing'
  const from = sentFrom(cur.messages.slice(0, cut))
  const system = systemText(cur, from)
  const longest = Math.min(2000, Math.round(size / 10))
  // what doesn't fit in the context is left out, oldest first, so the rest can still be read
  const room = size * 0.9 - longest - guessTokens(system + SUMMARIZE)
  let older = cur.messages.slice(from, cut).filter((m) => m.role === 'user' || m.content.trim())
  while (older.length > 1 && guessMessages(older) > room) {
    older = older.slice(1)
    while (older[0]?.role === 'assistant') older = older.slice(1)
  }
  const body: ChatRequest = {
    model,
    messages: withSystemPrompt(
      [
        ...apiMsgs(older),
        { role: 'user', content: SUMMARIZE + (cur.messages[from]?.summary ? SUMMARIZE_AGAIN : '') },
      ],
      system,
    ),
    temperature: 0.2,
    enable_thinking: false,
    stream: true,
    max_completion_tokens: longest,
  }
  let summary = ''
  for await (const ev of api.chat(body, signal)) {
    if (ev.object === 'nektar.load') {
      chat.phase = ev.state === 'loaded' ? 'summarizing' : loadPhase(ev.state)
      continue
    }
    summary += ev.choices?.[0]?.delta?.content ?? ''
  }
  summary = summary.trim()
  if (!summary) throw new Error('the model wrote nothing')
  return summary
}

/** Summarizes the messages before `cut`, and keeps the summary on the message at `cut`. */
async function summarize(cur: Conv, cut: number, model: string, size: number, signal: AbortSignal) {
  const summary = await writeSummary(cur, cut, model, size, signal)
  cur.messages[cut]!.summary = summary
}

/**
 * A summary of the shown branch's messages before `m`, for a conversation forked from it: the
 * one on `m`, which already says it, or one the model writes now. Nothing when no message comes
 * before it. Throws when it couldn't, or was stopped.
 */
export async function summaryBefore(cur: Conv, m: Msg): Promise<string> {
  const cut = cur.messages.indexOf(m)
  if (m.summary) return m.summary
  if (cut <= 0) return ''
  if (chat.busy) throw new Error('Nektar is answering in another chat.')
  if (!settings.model) throw new Error('Choose a model first.')
  chat.busy = true
  chat.replying = false
  chat.compactFailed = null
  const ctl = new AbortController()
  abort = ctl
  chat.t0 = performance.now()
  chat.tFirst = 0
  chat.tokens = 0
  try {
    const end = await summaryTurn(cur, ctl.signal, 'summary', m.id)
    if (end.summary) {
      chat.phase = 'idle'
      return end.summary
    }
    chat.phase = end.stopped ? 'stopped' : 'error'
    throw new Error(end.stopped ? 'Stopped.' : (end.error ?? 'The model wrote nothing.'))
  } finally {
    chat.busy = false
    if (abort === ctl) abort = null
  }
}

const failure = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** Summarizes everything before the last question, to free up the open conversation's context.
 * The server writes the summary and keeps it on the question. */
export async function compactNow() {
  const cur = store.cur
  const model = settings.model
  const size = contextSize(model)
  if (chat.busy || store.loading || !cur || !model || !size) return
  if (cutFor(cur.messages, cur.messages.length, size, true) === null) return
  chat.busy = true
  chat.replying = false
  chat.compactFailed = null
  store.answering = cur
  const ctl = new AbortController()
  abort = ctl
  chat.t0 = performance.now()
  chat.tFirst = 0
  chat.tokens = 0
  const end = await summaryTurn(cur, ctl.signal, 'compact')
  const failed = end.summary || end.stopped || ctl.signal.aborted ? '' : (end.error ?? '')
  chat.busy = false
  chat.phase = failed ? 'error' : end.summary ? 'idle' : 'stopped'
  if (abort === ctl) abort = null
  if (failed) chat.compactFailed = { conv: cur.id, message: failed }
  store.answering = null
}

/** Sends what the user wrote and streams the answer, which the server writes and saves. */
export async function submit(text: string, extra?: Pick<Msg, 'images' | 'docs'>) {
  if (chat.busy || store.loading || !settings.model) return
  const cur = store.cur ?? newConv()
  keepCur(extra?.docs?.[0]?.name || text || 'Image')
  cur.messages.push(newMsg(cur, { role: 'user', content: text, ...extra }))
  await generate(false, cur.messages.length - 1, true)
}

/** Sends question `m` again with `text` in its place, as a new branch beside it, and streams the
 * answer. */
export async function sendEdited(m: Msg, text: string) {
  const cur = store.cur
  if (chat.busy || store.loading || !settings.model || !cur) return
  if (!branchQuestion(cur, m, text)) return
  await generate(false, cur.messages.length - 1)
}

/** Has a reply that was cut off go on, in the same message. */
export async function continueReply() {
  const cur = store.cur
  if (chat.busy || !cur || cur.messages.at(-1)?.role !== 'assistant') return
  await generate(true, cur.messages.length - 1)
}

/** Writes the answer again, beside the last one, which is kept as another branch. */
export async function regenerate() {
  const cur = store.cur
  if (chat.busy || !cur) return
  setReplyAside(cur)
  await generate(false, cur.messages.length)
}

export function stop() {
  abort?.abort()
  if (following) void stopTurn(following).catch(() => {})
}

/** The turn run by the server whose events the page follows, to stop it. */
let following: string | null = null

/** How long the stream of a turn's events may be quiet: the server says it's there every 15 s. */
const QUIET_FOR = 25_000

/** Waits before following a turn again: longer after each try, until the page is shown again. */
function beforeRetry(tries: number) {
  return new Promise<void>((resolve) => {
    const done = () => {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', shown)
      resolve()
    }
    const shown = () => {
      if (document.visibilityState === 'visible') done()
    }
    const timer = setTimeout(done, Math.min(500 * 2 ** tries, 5000))
    document.addEventListener('visibilitychange', shown)
  })
}

/** A phase the server names, as the page shows it, with the times the stats need. */
function enterPhase(phase: string) {
  if (phase === 'loading' || phase === 'waiting') chat.phase = loadPhase(phase)
  else {
    if (chat.phase === 'loading' || chat.phase === 'waiting') chat.tRead = performance.now()
    chat.phase = phase as Phase
  }
}

/** One of a turn's events, onto its conversation `conv` and the reply being written, `a`. */
function applyEvent(conv: Conv, a: Msg | null, event: TurnEvent) {
  switch (event.type) {
    case 'phase':
      enterPhase(event.phase)
      return
    case 'summary': {
      const m = conv.messages.find((m) => m.id === event.message)
      if (m) m.summary = event.summary
      return
    }
    case 'title':
      conv.title = event.title
      void refreshConversations()
      return
  }
  if (!a) return
  switch (event.type) {
    case 'start':
      // from the start: what the page had of it may be part of what follows
      for (const field of ['steps', 'sources', 'skills', 'error', 'stats'] as const) delete a[field]
      Object.assign(a, event.reply)
      break
    case 'reasoning':
      chat.tFirst ||= performance.now()
      chat.tokens++
      a.reasoning = (a.reasoning ?? '') + event.text
      break
    case 'content':
      chat.tFirst ||= performance.now()
      chat.tokens++
      a.content += event.text
      break
    case 'reply':
      Object.assign(a, event.fields)
      break
    case 'end':
      if (event.reply) Object.assign(a, event.reply)
      break
  }
}

/**
 * Follows a turn's events with `apply`; answers its end, or nothing when the server no longer
 * has the turn (it restarted). A stream that drops, or goes quiet, is followed again from the
 * last event, at once when the page is shown again. What comes after the end (a conversation's
 * new title) is followed on, but not again once the stream drops.
 */
function followTurn(turn: string, apply: (event: TurnEvent) => void): Promise<TurnEnd | null> {
  return new Promise((ended) => void follow(turn, apply, ended))
}

async function follow(
  turn: string,
  apply: (event: TurnEvent) => void,
  ended: (end: TurnEnd | null) => void,
) {
  following = turn
  let finished = false
  let seen = 0
  let heard = Date.now()
  let stream: AbortController | null = null
  const watch = setInterval(() => {
    if (Date.now() - heard > QUIET_FOR) stream?.abort()
  }, 5000)
  const shown = () => {
    if (document.visibilityState === 'visible' && Date.now() - heard > 5000) stream?.abort()
  }
  document.addEventListener('visibilitychange', shown)
  try {
    for (let tries = 0; ; tries++) {
      stream = new AbortController()
      heard = Date.now()
      try {
        for await (const { id, event } of turnEvents(turn, seen, stream.signal)) {
          heard = Date.now()
          seen = id
          tries = 0
          apply(event)
          if (event.type === 'end') {
            finished = true
            if (following === turn) following = null
            ended(event)
          }
        }
        // the server closed the stream: there is no more
        if (finished) return
      } catch (e) {
        if (finished || (e instanceof TurnError && e.status === 404)) return
      }
      await beforeRetry(tries)
    }
  } finally {
    if (following === turn) following = null
    clearInterval(watch)
    document.removeEventListener('visibilitychange', shown)
    if (!finished) ended(null)
  }
}

/** A reply whose turn the server no longer has, as it saved it. */
async function savedReply(conv: Conv, a: Msg) {
  const saved = await getConversation(conv.id).catch(() => null)
  const reply = saved?.messages.find((m) => m.id === a.id)
  if (reply) Object.assign(a, reply)
  if (!a.finish || a.finish === 'running') a.finish = 'incomplete'
}

/** The page's state once a turn it followed has ended. */
function turnEnded(a: Msg) {
  chat.busy = false
  chat.phase = a.finish === 'error' ? 'error' : a.finish === 'aborted' ? 'stopped' : 'idle'
  abort = null
  store.answering = null
  void refreshConversations()
}

/** The settings a turn is written with, as the page has them now. */
const turnSettings = () => ({
  model: settings.model!,
  temperature: settings.temp,
  reasoning: settings.reason,
  web: settings.web && engine.webOk,
  maxTokens: settings.maxTok || null,
})

/** Waits, a moment at most, for what the server reads a turn from: the conversation, its prompt,
 * the skills. */
const afterSaves = () =>
  Promise.race([afterAllWrites(), new Promise((resolve) => setTimeout(resolve, 3000))])

/**
 * A new question's reply, written by the server: the turn starts with the question and the ids
 * the page made, and the page follows it. The server summarizes the older messages first when
 * the context is too full, and names a new conversation after its first reply.
 */
async function serverTurn(cur: Conv, a: Msg, signal: AbortSignal) {
  const at = cur.messages.length - 2
  const question = cur.messages[at]!
  const chosen = findSkill(skills.next)
  skills.next = null
  await afterSaves()
  chat.phase = 'reading'
  chat.t0 = performance.now()
  chat.tRead = chat.t0
  let turn: string
  try {
    if (signal.aborted) throw new DOMException('stopped', 'AbortError')
    turn = await startTurn({
      conversation: summaryOf(cur),
      kind: 'send',
      question: $state.snapshot(question) as Msg,
      reply: a.id,
      skill: chosen?.id ?? null,
      settings: turnSettings(),
    })
  } catch (e) {
    // not started: the page keeps the question, as it would a turn that failed
    if (signal.aborted) a.finish = 'aborted'
    else {
      a.finish = 'error'
      a.error = 'Error: ' + failure(e)
    }
    turnEnded(a)
    saveTurn(cur, at)
    return
  }
  void refreshConversations()
  // stopped while it started
  if (signal.aborted) void stopTurn(turn).catch(() => {})
  const end = await followTurn(turn, (event) => applyEvent(cur, a, event))
  if (!end) await savedReply(cur, a)
  turnEnded(a)
}

/**
 * A summary written by the server: with "compact", of everything before the last question, kept
 * on it; with "summary", of what comes before `message`, for a fork. Answers how it ended.
 */
async function summaryTurn(
  cur: Conv,
  signal: AbortSignal,
  kind: 'compact' | 'summary',
  message = '',
): Promise<TurnEnd> {
  await afterSaves()
  chat.phase = 'summarizing'
  let turn: string
  try {
    if (signal.aborted) return { type: 'end', stopped: true }
    const conversation = summaryOf(cur)
    const settings = turnSettings()
    turn = await startTurn(
      kind === 'compact'
        ? { conversation, settings, kind }
        : { conversation, settings, kind, message },
    )
  } catch (e) {
    return { type: 'end', error: failure(e) }
  }
  if (signal.aborted) void stopTurn(turn).catch(() => {})
  const end = await followTurn(turn, (event) => applyEvent(cur, null, event))
  return end ?? { type: 'end', error: 'Nektar stopped while it summarized.' }
}

/** Follows the reply being written in `conv`, if one is, as when the page is opened again while
 * the server writes it. */
export async function joinTurn(conv: Conv) {
  if (chat.busy || !conv.messages.length) return
  const info = await runningTurn(conv.id).catch(() => undefined)
  if (chat.busy || store.cur !== conv) return
  const a = conv.messages.find((m) => m.id === info?.reply) ?? conv.messages.at(-1)!
  if (!info) {
    // ended after the conversation was read: as the server saved it
    if (a.finish === 'running') await savedReply(conv, a)
    return
  }
  if (info.kind !== 'send') return
  chat.busy = true
  chat.replying = true
  chat.compactFailed = null
  chat.phase = 'reading'
  chat.t0 = performance.now()
  chat.tRead = chat.t0
  chat.tFirst = 0
  chat.tokens = 0
  store.answering = conv
  const end = await followTurn(info.turn, (event) => applyEvent(conv, a, event))
  if (!end) await savedReply(conv, a)
  turnEnded(a)
}

async function generate(cont: boolean, start: number, server = false) {
  const cur = store.cur
  const model = settings.model
  if (!cur || !model) return
  chat.busy = true
  chat.replying = true
  chat.compactFailed = null
  // the reply goes on in this conversation when another is opened
  store.answering = cur
  const ctl = new AbortController()
  abort = ctl

  // what the request is made of: every message so far (a cut-off reply's too), less the new reply
  const end = cur.messages.length
  let a: Msg
  if (cont && cur.messages.at(-1)?.role === 'assistant') {
    a = cur.messages.at(-1)!
    a.content = a.content.replace(/\s+$/, '')
  } else {
    cont = false
    cur.messages.push(newMsg(cur, { role: 'assistant', content: '', reasoning: '' }))
    a = cur.messages.at(-1)! // the reactive copy
  }
  delete a.finish
  delete a.error
  chat.tFirst = 0
  chat.tokens = 0

  if (server) {
    await serverTurn(cur, a, ctl.signal)
    return
  }

  // Too full a context leaves the reply no room: the older messages are summarized first.
  let saveFrom = start
  const size = contextSize(model)
  const prompt = findPrompt(cur.promptId)?.text ?? ''
  if (size && tokensUsed(cur.messages, end, prompt) > COMPACT_AT * size) {
    const cut = cutFor(cur.messages, end, size)
    if (cut !== null) {
      chat.t0 = performance.now()
      try {
        await summarize(cur, cut, model, size, ctl.signal)
        saveFrom = Math.min(saveFrom, cut)
      } catch (e) {
        if (!ctl.signal.aborted) a.error = "Couldn't summarize the earlier messages: " + failure(e)
      }
    }
  }

  chat.phase = 'reading'
  chat.t0 = performance.now()
  chat.tRead = chat.t0

  // From the latest summary on. A past turn with no answer text (stopped while reasoning) is not
  // sent back: the model never saw a turn that is all reasoning, and answers it by thinking out
  // loud.
  const from = sentFrom(cur.messages.slice(0, end))
  const hist = cur.messages
    .slice(from, end)
    .filter(
      (m, k, arr) =>
        !(m.role === 'assistant' && !m.content.trim() && !(cont && k === arr.length - 1)),
    )
  // Tools: web search's two, whose calls the page runs against /web/*, and use_skill, which loads
  // a skill. Each round the page runs the model's calls and sends the results back. The tools
  // stay in every request, so FLM's prefix cache still matches.
  const webOn = settings.web && !cont
  const choices = cont ? [] : usableSkills()
  const skillsOn = choices.length > 0
  const toolsOn = webOn || skillsOn
  let msgs = apiMsgs(hist, from)
  const toolSystem = [webOn ? webSystem() : '', skillsOn ? skillsSystem(choices) : '']
    .filter(Boolean)
    .join('\n\n')
  if (toolSystem) msgs.unshift({ role: 'system', content: toolSystem })
  if (webOn) {
    a.steps = []
    a.sources = []
  }
  msgs = withSystemPrompt(msgs, systemText(cur, from))
  if (cont) msgs.push({ role: 'user', content: CONTINUE })
  // the skills the conversation has loaded, which needn't load again; and the one the user chose
  const loaded = skillsIn(cur.messages.slice(0, end))
  const chosen = cont ? undefined : findSkill(skills.next)
  if (!cont) {
    delete a.skills
    skills.next = null
  }
  if (chosen?.name.trim() && chosen.text.trim()) {
    const used: UsedSkill = { name: chosen.name.trim(), text: chosen.text, chosen: true }
    a.skills = [used]
    loaded.push(used)
    msgs.push(...skillExchange([used], String(end - 1)))
  }

  const body: ChatRequest = {
    model,
    messages: msgs,
    temperature: settings.temp,
    enable_thinking: settings.reason,
    stream: true,
    stream_options: { include_usage: true },
  }
  if (settings.maxTok) body.max_completion_tokens = settings.maxTok
  if (toolsOn) {
    body.tools = [...(webOn ? WEB_TOOLS : []), ...(skillsOn ? [skillTool(choices)] : [])]
    body.tool_choice = 'auto'
  }

  let finish: string | null = null
  let usage: api.Usage | null = null
  let timings: api.Timings | null = null
  let loadS: number | null = null
  let outTotal = 0
  let sawUsage = false
  let searches = 0
  try {
    for (let round = 0; ; round++) {
      const calls: { id: string; name: string; args: string }[] = []
      let roundText = ''
      let roundReason = ''
      finish = null
      usage = null
      timings = null
      if (round && a.reasoning && !a.reasoning.endsWith('\n\n')) a.reasoning += '\n\n'
      for await (const ev of api.chat(body, ctl.signal)) {
        if (ev.object === 'nektar.load') {
          if (ev.state !== 'loaded') chat.phase = loadPhase(ev.state)
          else {
            chat.phase = 'reading'
            chat.tRead = performance.now()
            loadS = ev.load_s ?? null
          }
          continue
        }
        if (ev.usage) usage = ev.usage
        if (ev.timings) timings = ev.timings
        const ch = ev.choices?.[0]
        if (!ch) continue
        const d = ch.delta ?? {}
        for (const tc of d.tool_calls ?? []) {
          const i = tc.index ?? calls.length
          const c = (calls[i] ??= { id: '', name: '', args: '' })
          if (tc.id) c.id = tc.id
          if (tc.function?.name) c.name += tc.function.name
          if (tc.function?.arguments) c.args += tc.function.arguments
        }
        const reasoning = d.reasoning_content ?? d.reasoning
        if (reasoning) {
          chat.tFirst ||= performance.now()
          chat.tokens++
          roundReason += reasoning
          a.reasoning = (a.reasoning ?? '') + reasoning
          if (chat.phase !== 'writing') chat.phase = 'thinking'
        }
        if (d.content) {
          chat.tFirst ||= performance.now()
          chat.tokens++
          roundText += d.content
          a.content += d.content
          chat.phase = 'writing'
        }
        if (ch.finish_reason) finish = ch.finish_reason
      }
      if (usage) {
        sawUsage = true
        outTotal += usage.completion_tokens ?? 0
      }
      const live = calls.filter((c) => c?.name)
      if (!(toolsOn && live.length) || round >= MAX_ROUNDS) break
      // the round as the model wrote it (so FLM's cached prefix still matches), then the results
      body.messages.push({
        role: 'assistant',
        content: roundText,
        ...(roundReason.trim() ? { reasoning_content: roundReason } : {}),
        tool_calls: live.map((c, i): ToolCall => ({
          id: c.id || `call_${round}_${i}`,
          type: 'function',
          function: { name: c.name, arguments: c.args || '{}' },
        })),
      })
      const searching = live.some((c) => c.name !== SKILL_TOOL)
      if (searching) chat.phase = 'searching'
      for (const [i, c] of live.entries()) {
        let res: string
        if (c.name === SKILL_TOOL && skillsOn) res = useSkill(c, a, loaded)
        else if (!webOn || c.name === SKILL_TOOL) res = `There is no tool named ${c.name}.`
        else if (searches < WEB_ROUNDS) res = await runWebTool(c, a, ctl.signal)
        else
          res =
            'Search limit reached for this answer: answer now with what you found, citing the sources.'
        body.messages.push({
          role: 'tool',
          tool_call_id: c.id || `call_${round}_${i}`,
          name: c.name,
          content: res,
        })
      }
      if (searching) searches++
      if (a.content && !a.content.endsWith('\n')) a.content += '\n\n'
      chat.phase = 'reading'
    }
    a.finish = finish ?? 'incomplete'
  } catch (e) {
    if (ctl.signal.aborted) a.finish = 'aborted'
    else {
      a.finish = 'error'
      a.error = 'Error: ' + (e instanceof Error ? e.message : String(e))
    }
  }

  const t1 = performance.now()
  // No usage (stopped, failed): the count of streamed pieces stands in, marked as an estimate.
  const out = sawUsage ? outTotal : chat.tokens || null
  const pt = usage?.prompt_tokens
  const cached = usage?.prompt_tokens_details?.cached_tokens ?? 0
  const ttft = chat.tFirst ? (chat.tFirst - chat.t0) / 1000 : null
  const read = pt != null ? Math.max(0, pt - cached) : 0
  const stats: Stats = {
    prompt: pt,
    cached,
    out,
    approx: !sawUsage && !!chat.tokens,
    ttft,
    load: loadS,
    pps:
      usage?.prefill_speed_tps ??
      timings?.prompt_per_second ??
      (read > 0 && ttft && ttft > 0 ? read / ttft : null),
    tps:
      usage?.decoding_speed_tps ??
      timings?.predicted_per_second ??
      (out && chat.tFirst && t1 - chat.tFirst > 2000
        ? (out > 1 ? out - 1 : out) / ((t1 - chat.tFirst) / 1000)
        : null),
    from,
  }
  a.stats = stats
  chat.busy = false
  chat.phase = a.finish === 'error' ? 'error' : a.finish === 'aborted' ? 'stopped' : 'idle'
  abort = null
  saveTurn(cur, saveFrom)
  store.answering = null
}
