<script lang="ts">
  // Settings' "flm serve": whether the flm serve Nektar starts runs, and what it starts with.
  import { flmServe, restartServe, saveServe } from './flm-serve.svelte'
  import { serveStateText } from './runners'
  import { pretty } from './util'

  const POWER_MODES = ['powersaver', 'balanced', 'performance', 'turbo']

  const serve = $derived(flmServe.status)
  /** Nektar started the one that runs, so it can start it again */
  const owned = $derived(serve?.state === 'running' || serve?.state === 'starting')
  /** the installed models, and the saved one even if it isn't installed now */
  const startModels = $derived.by(() => {
    const models = serve?.models ?? []
    const saved = serve?.settings.model
    return saved && !models.includes(saved) ? [saved, ...models] : models
  })
  const note = $derived.by(() => {
    if (serve?.state === 'external')
      return 'Nektar leaves this flm serve running when it quits. These settings apply the next time Nektar starts it.'
    if (owned)
      return serve?.applied
        ? 'Nektar stops it when it quits.'
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })
</script>

{#if serve?.available}
  <div class="card form" id="flm-serve">
    <h2 class="h2">flm serve</h2>
    <div class="row">
      <span class="status" data-ok={String(serve.state === 'running' || serve.state === 'external')}
        ><i></i>{serveStateText(serve.state)}</span
      >
      {#if serve.state !== 'external'}
        <button class="sbtn" onclick={restartServe} disabled={flmServe.restarting || serve.state === 'starting'}
          >{owned ? 'Restart flm serve' : 'Start flm serve'}</button
        >
      {/if}
    </div>
    {#if note}<p class="sub" style="margin:0">{note}</p>{/if}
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
        <button aria-pressed={!serve.settings.start} onclick={() => saveServe({ start: false })}>Off</button>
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
