<script lang="ts">
  // Settings' "llama.cpp": the llama-server Nektar runs, or one it uses as it is: whether it
  // runs, and what Nektar starts it with. The command is the config file's to set.
  import { hasLlamaCard, llamaServe, restartLlamaServe, saveLlamaServe } from './llama-serve.svelte'
  import { serveStateText } from './runners'
  import { textOrNull } from './util'

  const router = $derived(llamaServe.status)
  /** Nektar started the one that runs, so it can start it again */
  const owned = $derived(router?.state === 'running' || router?.state === 'starting')
  const state = $derived.by(() => {
    if (llamaServe.busy) return 'Applying…'
    if (router?.state === 'external' && !router.available) return 'Started outside Nektar'
    return serveStateText(router?.state)
  })
  const note = $derived.by(() => {
    if (!router) return ''
    if (!router.available) return `Nektar uses the llama-server at ${router.url} as it is.`
    if (router.state === 'external')
      return 'Something else answers on the port Nektar chose for llama-server. Restart Nektar to pick another.'
    if (owned)
      return router.applied
        ? `It answers at ${router.url}. Nektar stops it when it quits, and starts it again when models are added or removed.`
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })
</script>

{#if router && hasLlamaCard()}
  <div class="card form" id="llama-serve">
    <h2 class="h2">llama.cpp</h2>
    <div class="row">
      <span class="status" data-ok={String(router.state === 'running' || router.state === 'external')}
        ><i></i>{state}</span
      >
      {#if router.available}
        <button class="sbtn" onclick={restartLlamaServe} disabled={llamaServe.busy || router.state === 'starting'}
          >{owned ? 'Restart llama-server' : 'Start llama-server'}</button
        >
      {/if}
    </div>
    {#if note}<p class="sub" style="margin:0">{note}</p>{/if}
    {#if router.state === 'failed' && router.error}
      <pre class="serve-error">{router.error}</pre>
    {/if}
    {#if router.available}
      <p class="sub" style="margin:0">Its log, with what each model writes as it loads, is in {router.log}</p>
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
          readonly
          aria-describedby="llama-command-where"
          value={router.settings.command ?? 'llama-server'}
        />
        {#if router.command_error}
          <small class="serve-problem">{router.command_error}</small>
        {:else if router.command}
          <small class="sub">Runs {router.command}</small>
        {/if}
        <small class="sub" id="llama-command-where">
          Set in Nektar's config file{#if router.config_file}, <code>{router.config_file}</code>{/if}, as
          <code>command</code> under <code>[llama_server]</code>: Settings can't choose a program to run.
        </small>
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
