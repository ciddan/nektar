// A chat turn: the request built from the conversation, the reply streamed into it.
import * as api from './api'
import type { ApiMessage, ChatRequest, ToolCall } from './api'
import {
  keepCur,
  newConv,
  saveTurn,
  store,
  type Msg,
  type Stats,
  type WebStep,
} from './convs.svelte'
import { readsImages } from './engine.svelte'
import { findPrompt } from './prompts.svelte'
import { settings } from './settings.svelte'
import { attachmentPath } from './store-api'

export type Phase =
  | 'idle'
  | 'loading'
  | 'reading'
  | 'thinking'
  | 'writing'
  | 'searching'
  | 'error'
  | 'stopped'

export const chat = $state({
  busy: false,
  phase: 'idle' as Phase,
  /** while a reply streams: when it started, when the first token came, tokens counted */
  t0: 0,
  /** when the prompt reading began: t0, or the end of the model's load */
  tRead: 0,
  tFirst: 0,
  tokens: 0,
})

let abort: AbortController | null = null

/** A reply is being written in the open conversation. */
export const answeringHere = () => chat.busy && store.answering?.id === store.cur?.id

/** How many times one answer may search or open pages. */
const WEB_ROUNDS = 3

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

/** A user turn with documents: their text first, each with its name, then what the user wrote. */
function msgText(m: Msg): string {
  if (!m.docs?.length) return m.content || ''
  return (
    m.docs
      .map(
        (d) =>
          `Attached document "${d.name}"` +
          (d.pages ? ` (${d.pages} ${d.pages === 1 ? 'page' : 'pages'})` : '') +
          ':\n\n' +
          (d.text || '(no text: the pages are attached as images)'),
      )
      .join('\n\n---\n\n') +
    '\n\n---\n\n' +
    (m.content || '')
  )
}

function apiMsg(m: Msg): ApiMessage {
  const t = msgText(m)
  const content =
    m.images?.length && readsImages()
      ? [
          ...(t ? [{ type: 'text' as const, text: t }] : []),
          ...m.images.map((hash) => ({
            type: 'image_url' as const,
            image_url: { url: attachmentPath(hash) },
          })),
        ]
      : t
  const out: ApiMessage = { role: m.role, content }
  if (m.role === 'assistant' && m.reasoning?.trim()) out.reasoning_content = m.reasoning
  return out
}

/** The system prompt goes first. Qwen's chat templates take one system message, at the start,
 * so it is merged into one that is already there (web search's) rather than added beside it. */
export function withSystemPrompt(msgs: ApiMessage[], sys: string): ApiMessage[] {
  const sp = sys.trim()
  if (!sp) return msgs
  const first = msgs[0]
  if (first?.role === 'system')
    return [{ ...first, content: sp + '\n\n' + String(first.content) }, ...msgs.slice(1)]
  return [{ role: 'system', content: sp }, ...msgs]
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

/** Sends what the user wrote and streams the answer. */
export async function submit(text: string, extra?: Pick<Msg, 'images' | 'docs'>) {
  if (chat.busy || store.loading || !settings.model) return
  const cur = store.cur ?? newConv()
  const um: Msg = { role: 'user', content: text, ...extra }
  keepCur(extra?.docs?.[0]?.name || text || 'Image')
  cur.messages.push(um)
  await generate(false, cur.messages.length - 1)
}

/** Writes the answer again: the last assistant turn is replaced. */
export async function regenerate() {
  const cur = store.cur
  if (chat.busy || !cur) return
  if (cur.messages.at(-1)?.role === 'assistant') cur.messages.pop()
  await generate(false, cur.messages.length)
}

export function stop() {
  abort?.abort()
}

async function generate(cont: boolean, start: number) {
  const cur = store.cur
  const model = settings.model
  if (!cur || !model) return
  chat.busy = true
  // the reply goes on in this conversation when another is opened
  store.answering = cur
  const ctl = new AbortController()
  abort = ctl

  let a: Msg
  if (cont && cur.messages.at(-1)?.role === 'assistant') {
    a = cur.messages.at(-1)!
    a.content = a.content.replace(/\s+$/, '')
  } else {
    cont = false
    cur.messages.push({ role: 'assistant', content: '', reasoning: '' })
    a = cur.messages.at(-1)! // the reactive copy
  }
  delete a.finish
  delete a.error

  chat.phase = 'reading'
  chat.t0 = performance.now()
  chat.tRead = chat.t0
  chat.tFirst = 0
  chat.tokens = 0

  // A past turn with no answer text (stopped while reasoning) is not sent back: the model never
  // saw a turn that is all reasoning, and answers it by thinking out loud.
  const hist = (cont ? cur.messages : cur.messages.slice(0, -1)).filter(
    (m, k, arr) =>
      !(m.role === 'assistant' && !m.content.trim() && !(cont && k === arr.length - 1)),
  )
  // Web search: the model gets two tools; each round the page runs its calls against /web/* and
  // sends the results back. The tools stay in every request, so FLM's prefix cache still matches.
  const webOn = settings.web && !cont
  let msgs = hist.map(apiMsg)
  if (webOn) {
    msgs.unshift({ role: 'system', content: webSystem() })
    a.steps = []
    a.sources = []
  }
  msgs = withSystemPrompt(msgs, findPrompt(cur.promptId)?.text ?? '')

  const body: ChatRequest = {
    model,
    messages: msgs,
    temperature: settings.temp,
    enable_thinking: settings.reason,
    stream: true,
    stream_options: { include_usage: true },
  }
  if (settings.maxTok) body.max_completion_tokens = settings.maxTok
  if (webOn) {
    body.tools = WEB_TOOLS
    body.tool_choice = 'auto'
  }

  let finish: string | null = null
  let usage: api.Usage | null = null
  let timings: api.Timings | null = null
  let loadS: number | null = null
  let outTotal = 0
  let sawUsage = false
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
          if (ev.state === 'loading') chat.phase = 'loading'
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
        if (d.reasoning_content) {
          chat.tFirst ||= performance.now()
          chat.tokens++
          roundReason += d.reasoning_content
          a.reasoning = (a.reasoning ?? '') + d.reasoning_content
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
      if (!(webOn && live.length) || round >= WEB_ROUNDS + 1) break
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
      chat.phase = 'searching'
      for (const [i, c] of live.entries()) {
        const res =
          round < WEB_ROUNDS
            ? await runWebTool(c, a, ctl.signal)
            : 'Search limit reached for this answer: answer now with what you found, citing the sources.'
        body.messages.push({
          role: 'tool',
          tool_call_id: c.id || `call_${round}_${i}`,
          name: c.name,
          content: res,
        })
      }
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
  }
  a.stats = stats
  chat.busy = false
  chat.phase = a.finish === 'error' ? 'error' : a.finish === 'aborted' ? 'stopped' : 'idle'
  abort = null
  saveTurn(cur, start)
  store.answering = null
}
