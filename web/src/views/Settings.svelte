<script lang="ts">
  import { onMount } from 'svelte'
  import { COMPACT_AT } from '../lib/context.svelte'
  import { engine, modelName, refresh } from '../lib/engine.svelte'
  import { flmServe, loadServe, restartServe, saveServe } from '../lib/flm-serve.svelte'
  import {
    llamaServe,
    loadLlamaServe,
    restartLlamaServe,
    saveLlamaServe,
  } from '../lib/llama-serve.svelte'
  import { loadRemote, remoteApi, saveRemote } from '../lib/remote-api.svelte'
  import ModelSampling from '../lib/ModelSampling.svelte'
  import { runnerInfo } from '../lib/runners'
  import { loadSampling, sampling } from '../lib/sampling.svelte'
  import { settings } from '../lib/settings.svelte'
  import SandboxCard from '../lib/SandboxCard.svelte'
  import WebSearchCard from '../lib/WebSearchCard.svelte'
  import { fmt, nf, pretty } from '../lib/util'

  let probing = $state(false)
  async function probe() {
    probing = true
    await Promise.all([refresh(), loadServe(), loadLlamaServe(), loadRemote()])
    probing = false
  }

  const h = $derived(engine.health)
  /** each runner's server Nektar has, and whether it answers */
  const answering = $derived.by(() => {
    const runners = h?.runners
    const servers = [{ name: 'flm serve', answers: runners?.flm ?? true }]
    const llama = runners?.['llama.cpp']
    if (llama != null) servers.push({ name: 'llama-server', answers: llama })
    const remote = runners?.remote
    if (remote != null) servers.push({ name: h?.remote_name ?? 'the remote API', answers: remote })
    return servers
  })

  onMount(() => {
    void loadServe()
    void loadLlamaServe()
    void loadRemote()
    void loadSampling()
  })

  const serve = $derived(flmServe.status)
  const POWER_MODES = ['powersaver', 'balanced', 'performance', 'turbo']
  /** the installed models, and the saved one even if it isn't installed now */
  const startModels = $derived.by(() => {
    const models = serve?.models ?? []
    const saved = serve?.settings.model
    return saved && !models.includes(saved) ? [saved, ...models] : models
  })
  const serveStates: Record<string, string> = {
    starting: 'Starting…',
    running: 'Running, started by Nektar',
    external: 'Running, started outside Nektar',
    failed: 'Stopped with an error',
    stopped: 'Not running',
  }
  const serveState = $derived(serveStates[serve?.state ?? 'stopped'])
  const serveNote = $derived.by(() => {
    if (serve?.state === 'external')
      return 'Nektar leaves this flm serve running when it quits. These settings apply the next time Nektar starts it.'
    if (serve?.state === 'running' || serve?.state === 'starting')
      return serve.applied
        ? 'Nektar stops it when it quits.'
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })
  const owned = $derived(serve?.state === 'running' || serve?.state === 'starting')

  const router = $derived(llamaServe.status)
  // the llama.cpp card: for a llama-server Nektar can run, or one it uses as it is
  const llamaCard = $derived(router?.available || router?.state === 'external')
  const routerOwned = $derived(router?.state === 'running' || router?.state === 'starting')
  const routerState = $derived.by(() => {
    if (llamaServe.busy) return 'Applying…'
    if (router?.state === 'external' && !router.available) return 'Started outside Nektar'
    return serveStates[router?.state ?? 'stopped']
  })
  const routerNote = $derived.by(() => {
    if (!router) return ''
    if (!router.available) return `Nektar uses the llama-server at ${router.url} as it is.`
    if (router.state === 'external')
      return "Something else answers on the port Nektar chose for llama-server. Restart Nektar to pick another."
    if (routerOwned)
      return router.applied
        ? `It answers at ${router.url}. Nektar stops it when it quits, and starts it again when models are added or removed.`
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })

  /** a text field's value, or null when it's empty */
  const textOrNull = (value: string) => value.trim() || null

  const remote = $derived(remoteApi.status)
  const remoteState = $derived.by(() => {
    if (remoteApi.busy) return 'Checking…'
    if (!remote?.name) return 'Not set up'
    if (remote.error) return `${remote.name} doesn't answer`
    const count = remote.models?.length ?? 0
    return `${remote.name} answers · ${count} ${count === 1 ? 'model' : 'models'}`
  })

  /** saves a new key and empties the field, which never shows the saved one */
  function saveKey(field: HTMLInputElement) {
    const key = field.value.trim()
    field.value = ''
    if (key) void saveRemote({}, key)
  }
</script>

<div class="page__body">
  <div class="wrap">
    <div style="display:flex;flex-direction:column;gap:16px">
      <div class="card form">
        <h2 class="h2">General</h2>
        <div class="field">
          <span>Appearance</span>
          <div class="seg">
            <button aria-pressed={settings.theme === 'dark'} onclick={() => (settings.theme = 'dark')}>Dark</button>
            <button aria-pressed={settings.theme === 'light'} onclick={() => (settings.theme = 'light')}>Light</button>
          </div>
        </div>
        <div class="field">
          <span>Hummingbird <small>on top of the message box</small></span>
          <div class="seg">
            <button aria-pressed={!settings.mascot} onclick={() => (settings.mascot = false)}>Hidden</button>
            <button aria-pressed={settings.mascot} onclick={() => (settings.mascot = true)}>Shown</button>
          </div>
        </div>
      </div>

      <div class="card form">
        <h2 class="h2">Model</h2>
        <div class="field">
          <span>Model</span>
          <select class="select" bind:value={settings.model}>
            {#if !settings.model}<option value={null}>Choose a model</option>{/if}
            {#each engine.models as m (m.id)}
              <option value={m.id}>{modelName(m.id)}</option>
            {/each}
          </select>
        </div>
        <div class="grid2">
          <div class="field">
            <span>Temperature <small>{fmt(settings.temp)}, for models without their own</small></span>
            <input type="range" class="range" min="0" max="2" step="0.1" bind:value={settings.temp} />
          </div>
          <div class="field">
            <span>Maximum output tokens <small>empty: no limit, it writes until it is done</small></span>
            <input
              class="input"
              type="number"
              min="16"
              step="16"
              placeholder="no limit"
              value={settings.maxTok ?? ''}
              oninput={(e) => {
                const n = parseInt(e.currentTarget.value, 10)
                settings.maxTok = n > 0 ? n : null
              }}
            />
          </div>
        </div>
        {#if settings.model && sampling.loaded}
          {#key settings.model}
            <ModelSampling model={settings.model} />
          {/key}
        {/if}
        <div class="field">
          <span>Reasoning</span>
          <div class="seg">
            <button aria-pressed={!settings.reason} onclick={() => (settings.reason = false)}>Off</button>
            <button aria-pressed={settings.reason} onclick={() => (settings.reason = true)}>On</button>
          </div>
        </div>
        <div class="field">
          <span
            >Auto-compaction <small
              >when a conversation fills {COMPACT_AT * 100}% of the context, the older messages are summarized
              before the next reply. Off, a click on the context meter in the top bar still compacts.</small
            ></span
          >
          <div class="seg" role="group" aria-label="Auto-compaction">
            <button aria-pressed={!settings.autoCompact} onclick={() => (settings.autoCompact = false)}>Off</button>
            <button aria-pressed={settings.autoCompact} onclick={() => (settings.autoCompact = true)}>On</button>
          </div>
        </div>
        <div class="field">
          <span>System prompts</span>
          <a class="settings-link" href="#prompts">Manage prompts…</a>
        </div>
      </div>

      <div class="card form">
        <h2 class="h2">Connection</h2>
        <div class="row">
          <button class="sbtn" onclick={probe} disabled={probing}>Check again</button>
          {#if !engine.online}
            <span class="status" data-ok="false"><i></i>Not connected</span>
          {:else}
            {#each answering as r (r.name)}
              <span class="status" data-ok={String(r.answers)}
                ><i></i>{r.name} {r.answers ? 'answers' : "doesn't answer"}</span
              >
            {/each}
          {/if}
        </div>
        {#if !engine.online && engine.error}
          <p class="sub" style="margin:0">{engine.error}</p>
        {/if}
      </div>

      <WebSearchCard />

      <SandboxCard />

      {#if remote}
        <div class="card form" id="remote-api">
          <h2 class="h2">Remote API</h2>
          <p class="sub" style="margin:0">
            An OpenAI-compatible API elsewhere, such as OpenAI, OpenRouter, or a vLLM, Ollama or LM Studio server on
            another machine. Its models are listed beside these, and its key stays in Nektar's server.
          </p>
          <div class="row">
            <span class="status" data-ok={String(!!remote.name && !remote.error)}><i></i>{remoteState}</span>
          </div>
          {#if remoteApi.error}<p class="serve-problem">{remoteApi.error}</p>{/if}
          {#if remote.error}<p class="serve-problem">{remote.error}</p>{/if}
          {#if !remote.can_save}
            <p class="sub" style="margin:0">Nektar has no config file, so these settings can't be saved.</p>
          {/if}

          <div class="field">
            <label for="remote-url">Address <small>as its documentation gives it, with the /v1</small></label>
            <input
              id="remote-url"
              class="input"
              spellcheck="false"
              placeholder="https://api.openai.com/v1"
              value={remote.url_from_env ?? remote.settings.url ?? ''}
              disabled={!!remote.url_from_env || remoteApi.busy || !remote.can_save}
              onchange={(e) => saveRemote({ url: textOrNull(e.currentTarget.value) })}
            />
            {#if remote.url_from_env}
              <small class="sub">NEKTAR_REMOTE_URL or --remote-url sets it, in place of the saved one</small>
            {/if}
          </div>
          <div class="field">
            <label for="remote-key">API key <small>kept in a file only you can read, and never shown again</small></label>
            <div class="row key-row">
              <input
                id="remote-key"
                class="input"
                type="password"
                autocomplete="off"
                spellcheck="false"
                placeholder={remote.has_key ? 'Saved. Type a new one to replace it' : 'None, for a server that needs none'}
                disabled={remoteApi.busy || !remote.can_save}
                onchange={(e) => saveKey(e.currentTarget)}
              />
              {#if remote.has_key}
                <button class="sbtn" disabled={remoteApi.busy} onclick={() => saveRemote({}, null)}>Forget key</button>
              {/if}
            </div>
            {#if remote.key_from_env}
              <small class="sub">NEKTAR_REMOTE_KEY sets it, in place of the saved one</small>
            {/if}
          </div>
          <div class="field">
            <label for="remote-models">Models <small>the ones to offer, separated by commas; empty: all it lists</small></label>
            <input
              id="remote-models"
              class="input"
              spellcheck="false"
              placeholder="all it lists"
              value={remote.settings.models.join(', ')}
              disabled={remoteApi.busy || !remote.can_save}
              onchange={(e) =>
                saveRemote({
                  models: e.currentTarget.value
                    .split(',')
                    .map((m) => m.trim())
                    .filter(Boolean),
                })}
            />
          </div>
          <div class="grid2">
            <div class="field">
              <label for="remote-name">Name <small>its models' heading</small></label>
              <input
                id="remote-name"
                class="input"
                placeholder={remote.name ?? 'its host'}
                value={remote.settings.name ?? ''}
                disabled={remoteApi.busy || !remote.can_save}
                onchange={(e) => saveRemote({ name: textOrNull(e.currentTarget.value) })}
              />
            </div>
            <div class="field">
              <label for="remote-context">Context <small>tokens, for a model its list doesn't say</small></label>
              <input
                id="remote-context"
                class="input"
                type="number"
                min="1024"
                step="1024"
                placeholder="32768"
                value={remote.settings.context ?? ''}
                disabled={remoteApi.busy || !remote.can_save}
                onchange={(e) => {
                  const n = parseInt(e.currentTarget.value, 10)
                  void saveRemote({ context: n > 0 ? n : null })
                }}
              />
            </div>
          </div>
          <div class="field">
            <span>Reads pictures <small>for a model its list doesn't say</small></span>
            <div class="seg">
              <button
                aria-pressed={!remote.settings.pictures}
                disabled={remoteApi.busy || !remote.can_save}
                onclick={() => saveRemote({ pictures: false })}>No</button
              >
              <button
                aria-pressed={remote.settings.pictures}
                disabled={remoteApi.busy || !remote.can_save}
                onclick={() => saveRemote({ pictures: true })}>Yes</button
              >
            </div>
          </div>
        </div>
      {/if}

      {#if serve?.available}
        <div class="card form" id="flm-serve">
          <h2 class="h2">flm serve</h2>
          <div class="row">
            <span class="status" data-ok={String(serve.state === 'running' || serve.state === 'external')}
              ><i></i>{serveState}</span
            >
            {#if serve.state !== 'external'}
              <button
                class="sbtn"
                onclick={restartServe}
                disabled={flmServe.restarting || serve.state === 'starting'}
                >{owned ? 'Restart flm serve' : 'Start flm serve'}</button
              >
            {/if}
          </div>
          {#if serveNote}<p class="sub" style="margin:0">{serveNote}</p>{/if}
          {#if serve.state === 'failed' && serve.error}
            <pre class="serve-error">{serve.error}</pre>
            <p class="sub" style="margin:0">Its output is in {serve.log}</p>
          {/if}
          {#if flmServe.error}<p class="serve-problem">{flmServe.error}</p>{/if}
          {#if serve.settings_error}
            <p class="serve-problem">{serve.settings_error}. Nektar uses the defaults until it's fixed.</p>
          {/if}

          <div class="field">
            <span>Start with Nektar <small>when flm serve isn't running already</small></span>
            <div class="seg">
              <button aria-pressed={serve.settings.start} onclick={() => saveServe({ start: true })}>On</button>
              <button aria-pressed={!serve.settings.start} onclick={() => saveServe({ start: false })}
                >Off</button
              >
            </div>
          </div>
          <div class="field">
            <label for="serve-model">Model to load at start</label>
            <select
              id="serve-model"
              class="select"
              value={serve.settings.model ?? ''}
              onchange={(e) => saveServe({ model: e.currentTarget.value || null })}
            >
              <option value="">None: flm serve loads one on the first chat</option>
              {#each startModels as tag (tag)}
                <option value={tag}>{pretty(tag)}</option>
              {/each}
            </select>
          </div>
          <div class="grid2">
            <div class="field">
              <label for="serve-ctx">Context length <small>--ctx-len</small></label>
              <input
                id="serve-ctx"
                class="input"
                type="number"
                min="512"
                step="1024"
                placeholder="the model's own"
                value={serve.settings.ctx_len ?? ''}
                onchange={(e) => {
                  const n = parseInt(e.currentTarget.value, 10)
                  void saveServe({ ctx_len: n > 0 ? n : null })
                }}
              />
            </div>
            <div class="field">
              <label for="serve-pmode">Power mode <small>--pmode</small></label>
              <select
                id="serve-pmode"
                class="select"
                value={serve.settings.power_mode ?? ''}
                onchange={(e) => saveServe({ power_mode: e.currentTarget.value || null })}
              >
                <option value="">FLM's default (performance)</option>
                {#each POWER_MODES as mode (mode)}
                  <option value={mode}>{mode}</option>
                {/each}
              </select>
            </div>
          </div>
          <div class="field">
            <label for="serve-extra">Extra arguments <small>for flm serve, as in a shell</small></label>
            <input
              id="serve-extra"
              class="input"
              spellcheck="false"
              placeholder="--prefix-slots 16"
              value={serve.settings.extra_args}
              onchange={(e) => saveServe({ extra_args: e.currentTarget.value })}
            />
          </div>
        </div>
      {/if}

      {#if router && llamaCard}
        <div class="card form" id="llama-serve">
          <h2 class="h2">llama.cpp</h2>
          <div class="row">
            <span class="status" data-ok={String(router.state === 'running' || router.state === 'external')}
              ><i></i>{routerState}</span
            >
            {#if router.available}
              <button
                class="sbtn"
                onclick={restartLlamaServe}
                disabled={llamaServe.busy || router.state === 'starting'}
                >{routerOwned ? 'Restart llama-server' : 'Start llama-server'}</button
              >
            {/if}
          </div>
          {#if routerNote}<p class="sub" style="margin:0">{routerNote}</p>{/if}
          {#if router.state === 'failed' && router.error}
            <pre class="serve-error">{router.error}</pre>
            <p class="sub" style="margin:0">Its output is in {router.log}</p>
          {/if}
          {#if llamaServe.error}<p class="serve-problem">{llamaServe.error}</p>{/if}
          {#if router.settings_error}
            <p class="serve-problem">{router.settings_error}. Nektar uses the defaults until it's fixed.</p>
          {/if}

          {#if router.available}
            <div class="field">
              <span>Start with Nektar</span>
              <div class="seg">
                <button
                  aria-pressed={router.settings.start}
                  disabled={llamaServe.busy}
                  onclick={() => saveLlamaServe({ start: true })}>On</button
                >
                <button
                  aria-pressed={!router.settings.start}
                  disabled={llamaServe.busy}
                  onclick={() => saveLlamaServe({ start: false })}>Off</button
                >
              </div>
            </div>
            <div class="field">
              <label for="llama-command">Command <small>a llama.cpp build of your own; Vulkan works well here</small></label>
              <input
                id="llama-command"
                class="input"
                spellcheck="false"
                placeholder="llama-server"
                value={router.settings.command ?? ''}
                onchange={(e) => saveLlamaServe({ command: textOrNull(e.currentTarget.value) })}
              />
              {#if router.command_error}
                <small class="serve-problem">{router.command_error}</small>
              {:else if router.command}
                <small class="sub">Runs {router.command}</small>
              {/if}
            </div>
            <div class="field">
              <label for="llama-models-dir">Models folder <small>where Nektar keeps its llama.cpp models</small></label>
              <input
                id="llama-models-dir"
                class="input"
                spellcheck="false"
                placeholder={router.default_models_dir}
                value={router.settings.models_dir ?? ''}
                onchange={(e) => saveLlamaServe({ models_dir: textOrNull(e.currentTarget.value) })}
              />
            </div>
            <div class="grid2">
              <div class="field">
                <label for="llama-idle">Free a model after <small>minutes unused</small></label>
                <input
                  id="llama-idle"
                  class="input"
                  type="number"
                  min="1"
                  step="5"
                  placeholder="never"
                  value={router.settings.idle_minutes ?? ''}
                  onchange={(e) => {
                    const n = parseInt(e.currentTarget.value, 10)
                    void saveLlamaServe({ idle_minutes: n > 0 ? n : null })
                  }}
                />
              </div>
              <div class="field">
                <label for="llama-extra">Extra arguments <small>for llama-server, as in a shell</small></label>
                <input
                  id="llama-extra"
                  class="input"
                  spellcheck="false"
                  placeholder="--flash-attn on"
                  value={router.settings.extra_args}
                  onchange={(e) => saveLlamaServe({ extra_args: e.currentTarget.value })}
                />
              </div>
            </div>
          {/if}
        </div>
      {/if}

      {#if router}
        <div class="card form" id="comfyui">
          <h2 class="h2">ComfyUI</h2>
          <!-- saved with llama.cpp's settings: their card says what went wrong, when it's shown -->
          {#if llamaServe.error && !llamaCard}<p class="serve-problem">{llamaServe.error}</p>{/if}
          <div class="field">
            <label for="comfyui-url">Address <small>where it answers; Nektar's skills make pictures with it</small></label>
            <input
              id="comfyui-url"
              class="input"
              spellcheck="false"
              placeholder="http://127.0.0.1:8188"
              value={router.settings.comfyui ?? ''}
              onchange={(e) => {
                const comfyui = textOrNull(e.currentTarget.value)
                void saveLlamaServe({ comfyui, hand_over: comfyui !== null && router!.settings.hand_over })
              }}
            />
          </div>
          <div class="field">
            <span>Sharing the GPU</span>
            <div class="seg">
              <button
                aria-pressed={!router.settings.hand_over}
                disabled={llamaServe.busy}
                onclick={() => saveLlamaServe({ hand_over: false })}>Side by side</button
              >
              <button
                aria-pressed={router.settings.hand_over}
                disabled={llamaServe.busy || !router.settings.comfyui}
                onclick={() => saveLlamaServe({ hand_over: true })}>Hand over</button
              >
            </div>
            <small class="sub"
              >{router.settings.hand_over
                ? "One at a time: a ComfyUI workflow waits for the reply being written, then the model leaves the card; a chat waits for ComfyUI's work, then ComfyUI's models leave. ComfyUI needs Nektar's nektar_gpu extension."
                : 'Both keep their models on the card, which has to hold them together.'}</small
            >
          </div>
          <div class="field">
            <span>Keep the prompt cache</span>
            <div class="seg">
              <button
                aria-pressed={router.settings.keep_cache}
                disabled={llamaServe.busy || !router.settings.hand_over}
                onclick={() => saveLlamaServe({ keep_cache: true })}>On</button
              >
              <button
                aria-pressed={!router.settings.keep_cache}
                disabled={llamaServe.busy || !router.settings.hand_over}
                onclick={() => saveLlamaServe({ keep_cache: false })}>Off</button
              >
            </div>
            <small class="sub"
              >{router.settings.hand_over
                ? "While ComfyUI works, the chat's prompt cache waits on disk in Nektar's data folder, so a long chat goes on without reading its prompt again. It can take a few GB until the model loads again. Only for a llama-server Nektar runs."
                : 'For handing the GPU over: side by side, the model keeps its cache on the card.'}</small
            >
          </div>
        </div>
      {/if}

      {#if h}
        <div class="card form">
          <h2 class="h2">System</h2>
          <div class="kv">
            <div><span>Context</span><b>{nf(h.context_tokens)}</b></div>
            <div><span>Replies done</span><b>{nf(h.scheduler.completed)}</b></div>
            <div><span>Stopped · failed</span><b>{nf(h.scheduler.cancelled)} · {nf(h.scheduler.failed)}</b></div>
            {#if h.system}
              <div>
                <span>{runnerInfo(h.runner).process ?? 'Runner'} resident</span><b
                  >{runnerInfo(h.runner).process ? fmt(h.system.engine_rss_gb) + ' GB' : '-'}</b
                >
              </div>
              <div><span>RAM free</span><b>{fmt(h.system.ram_avail_gb)} GB</b></div>
              <div><span>RAM total</span><b>{fmt(h.system.ram_total_gb)} GB</b></div>
            {/if}
          </div>
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .range {
    width: 100%;
    accent-color: var(--accent);
  }
  .kv {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 12px;
  }
  .kv div {
    padding: 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--surface-2);
  }
  .kv b {
    display: block;
    font-size: 22px;
    font-weight: 900;
  }
  .kv span {
    font-size: 12px;
    color: var(--ink-muted);
  }
  .settings-link {
    color: var(--accent-text);
    text-underline-offset: 3px;
  }
  .serve-error {
    margin: 0;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--code-bg);
    color: var(--ink-soft);
    font: 12px/1.5 var(--mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .key-row {
    flex-wrap: nowrap;
  }
  .key-row .input {
    flex: 1;
    min-width: 0;
  }
  .serve-problem {
    margin: 0;
    padding: 8px 12px;
    border-radius: 10px;
    background: var(--warn-tint);
    color: var(--warn-text);
    font-size: 13px;
  }
</style>
