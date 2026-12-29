<script lang="ts">
  // Settings' "flm serve": whether the flm serve Nektar starts runs, and what it starts with.
  import { flmServe, restartServe, saveServe } from './flm-serve.svelte'
  import NumberField from './NumberField.svelte'
  import { wholeOrNone } from './numbers'
  import { owns, serveStateText } from './runners'
  import ServeCard from './ServeCard.svelte'
  import StartWithNektar from './StartWithNektar.svelte'
  import { pretty } from './util'

  const POWER_MODES = ['powersaver', 'balanced', 'performance', 'turbo']

  const serve = $derived(flmServe.status)
  /** the installed models, and the saved one even if it isn't installed now */
  const startModels = $derived.by(() => {
    const models = serve?.models ?? []
    const saved = serve?.settings.model
    return saved && !models.includes(saved) ? [saved, ...models] : models
  })
  const note = $derived.by(() => {
    if (serve?.state === 'external')
      return 'Nektar leaves this flm serve running when it quits. These settings apply the next time Nektar starts it.'
    if (owns(serve?.state))
      return serve?.applied
        ? 'Nektar stops it when it quits.'
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })
</script>

{#if serve?.available}
  <ServeCard
    id="flm-serve"
    title="flm serve"
    name="flm serve"
    {serve}
    stands={serveStateText(serve.state)}
    answers={serve.state === 'running' || serve.state === 'external'}
    startable={serve.state !== 'external'}
    busy={flmServe.restarting}
    onstart={restartServe}
    {note}
    log={serve.state === 'failed' && serve.error ? `Its output is in ${serve.log}` : undefined}
    problem={flmServe.error}
  >
    <StartWithNektar
      start={serve.settings.start}
      save={(start) => saveServe({ start })}
      hint="when flm serve isn't running already"
    />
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
      <NumberField
        id="serve-ctx"
        label="Context length"
        hint="--ctx-len"
        value={serve.settings.ctx_len}
        read={wholeOrNone}
        save={(ctx_len) => saveServe({ ctx_len })}
        min={512}
        step={1024}
        placeholder="the model's own"
      />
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
  </ServeCard>
{/if}
