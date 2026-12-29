// A stand-in for FastFlowLM's `flm serve`, so the browser tests run without an NPU. It answers
// the routes the backend uses with FLM 1.0.14's shapes:
//
//   GET  /v1/version, /api/ps
//   GET  /v1/models              every model in MODELS, installed or not, the way FLM lists them
//   POST /v1/chat/completions    streamed: reasoning (unless think is false), content, a finish
//                                chunk, a usage chunk with FLM's timings, and [DONE]
//
// A chat with "slow" in it gets a reply of 200 pieces. A test that acts while a reply is written
// holds it: after `hold(n)`, each reply stops after n pieces and is still being written until the
// test calls `release()`, or `more(n)` for the next few. A test that stops a reply lets it
// `trickle()` first, as words arrive around the stop then, but never its last. A test about the
// stream itself, such as the thread following a growing reply, sets `delay` for a pause between
// the pieces.
// A request ending in a message containing "long one" is cut off (finish_reason "length"); one
// asking for a summary of the conversation is answered with SUMMARY. A request for a
// conversation's title goes in `titleRequests` instead, and gets `title`: nothing, unless a test
// sets one. A request for reply suggestions goes in `suggestRequests`, and gets `suggestions`, a
// line each.
// Every chat request is kept in `requests`; `disconnects` counts streams the client left early.
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'

export const MODELS = [
  {
    id: 'qwen3.6-hauhau:35b-a3b',
    object: 'model',
    owned_by: 'flm',
    capabilities: ['completion', 'vision', 'tools'],
    context_length: 32768,
    architecture: { input_modalities: ['text', 'image'], output_modalities: ['text'] },
  },
  {
    id: 'qwen3:0.6b',
    object: 'model',
    owned_by: 'flm',
    capabilities: ['completion'],
    context_length: 32768,
    architecture: { input_modalities: ['text'], output_modalities: ['text'] },
  },
  {
    id: 'qwen3.6-oga-hipep:27b',
    object: 'model',
    owned_by: 'flm',
    capabilities: ['completion', 'vision'],
    context_length: 32768,
    architecture: { input_modalities: ['text', 'image'], output_modalities: ['text'] },
  },
  {
    id: 'embed-small:300m',
    object: 'model',
    owned_by: 'flm',
    capabilities: ['embedding'],
    architecture: { input_modalities: ['text'], output_modalities: ['embeddings'] },
  },
]

/** FLM's catalog (model_list.json) for the models above; the folder names mark them installed */
export const CATALOG = {
  model_path: 'models',
  models: {
    'qwen3.6-hauhau': {
      '35b-a3b': {
        name: 'Qwen3.6-35B-A3B-Hauhau-NPU2',
        default_context_length: 32768,
        vlm: true,
        footprint: 20.6,
        size: 35e9,
      },
    },
    qwen3: {
      '0.6b': {
        name: 'Qwen3-0.6B-NPU2',
        default_context_length: 8192,
        // it thinks, and can be told not to: Off and On
        details: { family: 'qwen3', think: true, think_toggleable: true },
      },
    },
    'broken-model': { '4b': { name: 'Broken-Model', size: 4e9, fake_pull_failure: true } },
    'future-model': {
      '4b': {
        name: 'Future-Model',
        files: ['config.json'],
        fake_config_version: '1.0.15',
      },
    },
    'qwen3.6-oga-hipep': {
      '27b': {
        name: 'Qwen3.6-27B_gpuep',
        default_context_length: 32768,
        vlm: true,
        size: 120000,
        files: ['config.json', 'weights.bin', 'vision.bin'],
      },
    },
    'embed-small': {
      '300m': {
        name: 'Embed-Small-NPU2',
        size: 600e6,
        details: { family: 'embed-small' },
        model_kind: 'embedding',
        label: ['embeddings'],
      },
    },
  },
}

/** the usage chunk real flm serve 1.0.14 sends, with made-up numbers */
export const USAGE = {
  prompt_tokens: 42,
  prompt_tokens_details: { cached_tokens: 30 },
  completion_tokens: 3,
  total_tokens: 45,
  load_duration: 0.5,
  prefill_duration_ttft: 0.25,
  decoding_duration: 0.2,
  prefill_speed_tps: 168.0,
  decoding_speed_tps: 15.0,
  flm_prefix_cache: {
    lookup: 'hit',
    prompt_tokens: 42,
    saved: [{ slot: 1, slot_type: 'end', tokens: 42, kv_from: 30, bytes: 1048576 }],
    dropped: 0,
    slots_used: 1,
    slots_max: 8,
    bytes_used: 1048576,
    bytes_budget: 4294967296,
  },
}

/** what a request for a summary of the conversation gets */
export const SUMMARY = 'Notes: the user is planning a garden.'

export interface ChatMessage {
  role: string
  content: string | { type: string; text?: string; image_url?: { url: string } }[]
  reasoning_content?: string
  tool_calls?: { id: string; function: { name: string; arguments: string } }[]
  tool_call_id?: string
  /** a tool answer's tool */
  name?: string
}

/** a tool as a request offers it */
export interface ChatTool {
  function: {
    name: string
    parameters?: { properties?: Record<string, { enum?: string[] }> }
  }
}

/** a chat request as FLM received it, after the backend translated it */
export interface ChatBody {
  model: string
  stream?: boolean
  think?: boolean
  max_tokens?: number
  temperature?: number
  top_k?: number
  top_p?: number
  min_p?: number
  repetition_penalty?: number
  messages: ChatMessage[]
  stream_options?: { include_usage?: boolean }
  tools?: ChatTool[]
}

/** the pieces of a "slow" reply */
const SLOW_PIECES = 200

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** The stand-in SearXNG's engines, as its /config lists them. */
const SEARX_ENGINES = [
  { name: 'bing', categories: ['general'], enabled: true },
  { name: 'brave', categories: ['general'], enabled: true },
  { name: 'duckduckgo', categories: ['general'], enabled: true },
  { name: 'qwant', categories: ['general'], enabled: false },
  { name: 'bing images', categories: ['images'], enabled: true },
  { name: 'duckduckgo images', categories: ['images'], enabled: true },
  { name: 'giphy', categories: ['images'], enabled: false },
]

export class FakeFlm {
  readonly requests: ChatBody[] = []
  readonly titleRequests: ChatBody[] = []
  /** the answer to a request for a title */
  title = ''
  readonly suggestRequests: ChatBody[] = []
  /** the answer to a request for reply suggestions, a line each */
  suggestions: string[] = []
  /** a skill to load: a request that offers use_skill and ends with the user's message gets a
   * call to it, as a model that chose the skill would make */
  skillCall: string | null = null
  /** a query to search for: a request that offers the search tool and ends with the user's
   * message gets a call to it */
  searchCall: string | null = null
  /** the one engine that search names, if any */
  searchEngine: string | null = null
  /** the page of results it asks for, if not the first */
  searchPage: number | null = null
  /** code to run: a request that offers the run tool and ends with the user's message gets a
   * call to it */
  runCall: { language: 'python' | 'bash'; code: string } | null = null
  /** a picture to look at: a request that offers view_image and ends with run's answer gets a
   * call to it */
  viewCall: { path: string } | null = null
  /** a git repository to clone: a request that offers clone_repo and ends with the user's
   * message gets a call to it */
  cloneCall: { url: string; ref?: string } | null = null
  /** packages to install: a request that offers install_packages and ends with the user's
   * message gets a call to it */
  installCall: { manifest?: string; packages?: string[]; language?: string } | null = null
  /** a file to download: a request that offers download_file and ends with the user's message
   * gets a call to it */
  downloadCall: { url: string; name?: string } | null = null
  /** a skill's file to read: a request that offers read_skill_file and ends with use_skill's
   * answer gets a call to it */
  readCall: { skill: string; file: string } | null = null
  /** a document to read: a request that offers read_document and ends with the user's message
   * gets a call to it */
  documentCall: { document_type: string; topic: string; path?: string } | null = null
  /** changes to documents to propose, in order: a request that offers propose_document and ends
   * with the user's message or a tool's answer gets the next of them */
  proposeCalls: object[] = []
  /** what to do with the memories, in order, each a tool's name and its arguments: a request that
   * offers save_memory and ends with the user's message gets the next of them */
  memoryCalls: [string, object][] = []
  /** LoRAs to train, in order: a request that offers train_loras and ends with the user's message
   * gets the next of these calls */
  trainCalls: object[] = []
  /** then the samples it gets, a call for each */
  sampleCalls: object[] = []
  /** after loading a skill, the model makes a picture with its workflow (generate_image) */
  imageCall: { skill: string; file: string; slots?: object; wait?: boolean } | null = null
  /** words the model thinks before it calls a tool, 150 ms apart */
  thinkBeforeTools = ''
  /** what the model says before it calls a tool, by the tool: its words come after its
   * thinking, as the text of the round */
  sayBeforeTools: Record<string, string> = {}
  /** a reply to stream piece by piece, in place of the usual one */
  replyPieces: string[] | null = null
  /** what the model thinks before that reply, or a "slow" one, piece by piece */
  thinkPieces: string[] = []
  /** how the next chat requests go wrong, in order: answered with an HTTP status, and the wait
   * it asks for in seconds, or the connection broken after some words */
  readonly wrong: ({ status: number; retryAfter: number } | { brokenAfter: number })[] = []
  disconnects = 0
  /** what the backend searched DuckDuckGo for */
  readonly searches: string[] = []
  /** the query strings of the backend's searches through the stand-in SearXNG */
  readonly searxSearches: string[] = []
  /** ms between the pieces of a "slow" reply, of `replyPieces` and of `thinkPieces`; without it
   * they come at once */
  delay = 0
  /** how many pieces of thinking and text each reply may send by now */
  private allowed = Infinity
  /** the replies held, each waiting for more to be allowed */
  private readonly held = new Set<() => void>()
  private loaded: string | null = null
  private readonly server: Server = createServer((req, res) => void this.handle(req, res))

  get url() {
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}`
  }

  get last(): ChatBody {
    const last = this.requests.at(-1)
    if (!last) throw new Error('FLM has had no chat request')
    return last
  }

  start(): Promise<void> {
    return new Promise((resolve) => this.server.listen(0, '127.0.0.1', resolve))
  }

  /** Holds replies, those to chat messages and summaries, after `pieces` pieces: the ones being
   * written, and those asked for from now on. A stopped one ends as it would. */
  hold(pieces = 10) {
    this.allowed = pieces
  }

  /** Lets each held reply send `pieces` more, and holds it again. */
  more(pieces = 10) {
    this.allow(this.allowed + pieces)
  }

  /** Lets a held "slow" reply go on, a piece every `ms`, for a test that stops it meanwhile. It is
   * held again shortly before its end: however late the stop comes, there is a reply to stop. */
  trickle(ms = 100) {
    this.delay = ms
    this.allow(SLOW_PIECES - 10)
  }

  /** Lets the held replies go on to their end, and holds no more. */
  release() {
    this.allow(Infinity)
  }

  private allow(pieces: number) {
    this.allowed = pieces
    for (const goOn of this.held) goOn()
  }

  /** Waits until a reply may send its piece `n` (from 0), or its client has left. */
  private async maySend(n: number, res: ServerResponse) {
    while (n >= this.allowed && !res.destroyed)
      await new Promise<void>((resolve) => {
        const goOn = () => {
          this.held.delete(goOn)
          res.off('close', goOn)
          resolve()
        }
        this.held.add(goOn)
        res.once('close', goOn)
      })
  }

  stop(): Promise<void> {
    this.server.closeAllConnections()
    return new Promise((resolve) => this.server.close(() => resolve()))
  }

  private json(res: ServerResponse, body: unknown, status = 200) {
    res.writeHead(status, { 'Content-Type': 'application/json' })
    res.end(JSON.stringify(body))
  }

  /** A stand-in SearXNG under /searx/, for a backend given it: its general engines are bing,
   * brave and duckduckgo, of which duckduckgo answers with its bot check, and qwant, which it
   * has off itself. */
  private searx(req: IncomingMessage, res: ServerResponse) {
    const url = new URL(req.url ?? '/', 'http://searx')
    if (url.pathname === '/searx/healthz') return res.end('OK')
    if (url.pathname === '/searx/config') return this.json(res, { engines: SEARX_ENGINES })
    if (url.pathname === '/searx/search') {
      this.searxSearches.push(url.search)
      const asked = url.searchParams.get('engines')?.split(',') ?? ['bing', 'brave', 'duckduckgo']
      const results = ['bing', 'brave', 'qwant']
        .filter((name) => asked.includes(name))
        .map((name) => ({
          title: `From ${name}`,
          url: `https://${name}.example/`,
          content: '',
          engines: [name],
        }))
      const unresponsive = asked.includes('duckduckgo') ? [['duckduckgo', 'CAPTCHA']] : []
      return this.json(res, { results, answers: [], unresponsive_engines: unresponsive })
    }
    return this.json(res, { error: 'not found' }, 404)
  }

  private async handle(req: IncomingMessage, res: ServerResponse) {
    // DuckDuckGo's result pages, where the backend is sent for them: its bot check, so no test
    // asks the real one
    if (req.method === 'POST' && req.url === '/duckduckgo') {
      let form = ''
      for await (const piece of req) form += piece
      this.searches.push(new URLSearchParams(form).get('q') ?? '')
      res.writeHead(202, { 'Content-Type': 'text/html' })
      res.end('<html><body><div class="anomaly-modal">Select all squares</div></body></html>')
      return
    }
    if (req.method === 'GET' && req.url?.startsWith('/searx/')) return this.searx(req, res)
    if (req.method === 'GET') {
      if (req.url === '/v1/version') return this.json(res, { version: 'v1.0.14' })
      if (req.url === '/v1/models') return this.json(res, { object: 'list', data: MODELS })
      if (req.url === '/api/ps') {
        const models = this.loaded ? [{ name: this.loaded, model: this.loaded }] : []
        return this.json(res, { models })
      }
      if (req.url === '/api/npu/status') return this.json(res, { active_requests: 0 })
      return this.json(res, { error: 'not found' }, 404)
    }
    if (req.method !== 'POST' || req.url !== '/v1/chat/completions')
      return this.json(res, { error: 'not found' }, 404)

    let raw = ''
    for await (const piece of req) raw += piece
    const body = JSON.parse(raw) as ChatBody
    const asked = JSON.stringify(body.messages.at(-1)?.content ?? '')
    const naming = asked.includes('Write a title for this conversation')
    // (turns/suggest.rs's FORMAT)
    const suggesting = asked.includes('each on a line of its own')
    if (suggesting) {
      this.suggestRequests.push(body)
      return this.stream(res, body, [this.suggestions.join('\n')])
    }
    ;(naming ? this.titleRequests : this.requests).push(body)
    this.loaded = body.model
    const wrong = naming ? undefined : this.wrong.shift()
    if (wrong && 'status' in wrong) {
      res.setHeader('Retry-After', wrong.retryAfter)
      return this.json(res, { error: { message: 'too many requests' } }, wrong.status)
    }
    const slow = !naming && JSON.stringify(body.messages).includes('slow')
    if (!body.stream) {
      const message = { role: 'assistant', content: 'Hello there', reasoning_content: 'thinking' }
      const choice = { index: 0, finish_reason: 'stop', message }
      return this.json(res, {
        id: 'c1',
        object: 'chat.completion',
        choices: [choice],
        usage: USAGE,
      })
    }
    const offersSkills = body.tools?.some((t) => t.function.name === 'use_skill')
    // a message of Nektar's, such as the pictures a round showed the model, isn't the user's
    const fromNektar = asked.includes('This message is from Nektar')
    const fromUser = !naming && !fromNektar && body.messages.at(-1)?.role === 'user'
    if (this.skillCall && offersSkills && fromUser) {
      return this.callTool(res, body, 'use_skill', { name: this.skillCall })
    }
    const offersRead = body.tools?.some((t) => t.function.name === 'read_skill_file')
    const after = body.messages.at(-1)
    if (this.readCall && offersRead && after?.role === 'tool' && after.name === 'use_skill') {
      return this.callTool(res, body, 'read_skill_file', this.readCall)
    }
    const offersImages = body.tools?.some((t) => t.function.name === 'generate_image')
    if (this.imageCall && offersImages && after?.role === 'tool' && after.name === 'use_skill') {
      return this.callTool(res, body, 'generate_image', this.imageCall)
    }
    const offersPropose = body.tools?.some((t) => t.function.name === 'propose_document')
    if (this.proposeCalls.length && offersPropose && (fromUser || after?.role === 'tool')) {
      return this.callTool(res, body, 'propose_document', this.proposeCalls.shift()!)
    }
    const offersMemories = body.tools?.some((t) => t.function.name === 'save_memory')
    if (this.memoryCalls.length && offersMemories && fromUser) {
      return this.callTool(res, body, ...this.memoryCalls.shift()!)
    }
    const offersSearch = body.tools?.some((t) => t.function.name === 'search')
    if (this.searchCall && offersSearch && fromUser) {
      return this.callTool(res, body, 'search', {
        query: this.searchCall,
        ...(this.searchEngine && { engine: this.searchEngine }),
        ...(this.searchPage && { page: this.searchPage }),
      })
    }
    const offersClone = body.tools?.some((t) => t.function.name === 'clone_repo')
    if (this.cloneCall && offersClone && fromUser) {
      return this.callTool(res, body, 'clone_repo', this.cloneCall)
    }
    const offersInstall = body.tools?.some((t) => t.function.name === 'install_packages')
    if (this.installCall && offersInstall && fromUser) {
      return this.callTool(res, body, 'install_packages', this.installCall)
    }
    const offersDownload = body.tools?.some((t) => t.function.name === 'download_file')
    if (this.downloadCall && offersDownload && fromUser) {
      return this.callTool(res, body, 'download_file', this.downloadCall)
    }
    const offersView = body.tools?.some((t) => t.function.name === 'view_image')
    if (this.viewCall && offersView && after?.role === 'tool' && after.name === 'run') {
      return this.callTool(res, body, 'view_image', this.viewCall)
    }
    const offersDocuments = body.tools?.some((t) => t.function.name === 'read_document')
    if (this.documentCall && offersDocuments && fromUser) {
      return this.callTool(res, body, 'read_document', this.documentCall)
    }
    const offersTraining = body.tools?.some((t) => t.function.name === 'train_loras')
    if (this.trainCalls.length && offersTraining && fromUser) {
      return this.callTool(res, body, 'train_loras', this.trainCalls.shift()!)
    }
    if (this.sampleCalls.length && offersTraining && fromUser) {
      return this.callTool(res, body, 'training_samples', this.sampleCalls.shift()!)
    }
    const offersRun = body.tools?.some((t) => t.function.name === 'run')
    if (this.runCall && offersRun && fromUser) {
      return this.callTool(res, body, 'run', this.runCall)
    }
    const words = naming
      ? [this.title].filter(Boolean)
      : asked.includes('Summarize the conversation')
        ? [SUMMARY]
        : (this.replyPieces ??
          (slow ? Array<string>(SLOW_PIECES).fill('x') : ['Hello', ' there', '!']))
    const paced = slow || (!naming && this.replyPieces !== null)
    const ending = asked.includes('long one') ? 'length' : 'stop'
    const brokenAfter = wrong?.brokenAfter
    await this.stream(res, body, words, { paced, holds: !naming, ending, brokenAfter })
  }

  /** A reply that only calls a tool, as FLM streams a tool call. */
  private async callTool(res: ServerResponse, body: ChatBody, tool: string, args: object) {
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    const send = (data: unknown) =>
      res.write(`data: ${typeof data === 'string' ? data : JSON.stringify(data)}\n\n`)
    const chunk = (delta: object, finish: string | null = null) => ({
      id: 'c1',
      object: 'chat.completion.chunk',
      model: body.model,
      choices: [{ index: 0, delta, finish_reason: finish }],
    })
    const call = {
      index: 0,
      id: 'call_1',
      type: 'function',
      function: { name: tool, arguments: JSON.stringify(args) },
    }
    // thinks first, a word at a time, as a model does before it calls a tool
    if (this.thinkBeforeTools)
      for (const word of this.thinkBeforeTools.split(' ')) {
        send(chunk({ role: 'assistant', reasoning_content: word + ' ' }))
        await sleep(150)
      }
    const said = this.sayBeforeTools[tool]
    if (said) send(chunk({ role: 'assistant', content: said }))
    send(chunk({ role: 'assistant', tool_calls: [call] }))
    send(chunk({}, 'tool_calls'))
    if (body.stream_options?.include_usage)
      send({ id: 'c1', object: 'chat.completion.chunk', choices: [], usage: USAGE })
    send('[DONE]')
    res.end()
  }

  private async stream(
    res: ServerResponse,
    body: ChatBody,
    words: string[],
    { paced = false, holds = false, ending = 'stop', brokenAfter = Infinity } = {},
  ) {
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    let left = false
    res.on('close', () => {
      if (!res.writableFinished) {
        left = true
        this.disconnects++
      }
    })
    const send = (data: unknown) =>
      res.write(`data: ${typeof data === 'string' ? data : JSON.stringify(data)}\n\n`)
    const chunk = (delta: object, finish: string | null = null) => ({
      id: 'c1',
      object: 'chat.completion.chunk',
      model: body.model,
      choices: [{ index: 0, delta, finish_reason: finish }],
    })

    if (body.think !== false) send(chunk({ role: 'assistant', reasoning_content: 'Let me think.' }))
    let sent = 0
    /** One piece, once it may go. False when the client has left. */
    const piece = async (delta: object) => {
      if (holds) await this.maySend(sent, res)
      if (left) return false
      send(chunk(delta))
      sent++
      if (paced && this.delay) await sleep(this.delay)
      return true
    }
    if (paced)
      for (const thought of this.thinkPieces)
        if (!(await piece({ reasoning_content: thought }))) return
    for (const [i, word] of words.entries()) {
      if (i >= brokenAfter) return res.destroy()
      if (!(await piece({ content: word }))) return
    }
    // its end is held as one more piece: `hold(n)` of a reply of n has all its text, and goes on
    if (holds) await this.maySend(sent, res)
    if (left) return
    send(chunk({}, ending))
    if (body.stream_options?.include_usage)
      send({ id: 'c1', object: 'chat.completion.chunk', choices: [], usage: USAGE })
    send('[DONE]')
    res.end()
  }
}
