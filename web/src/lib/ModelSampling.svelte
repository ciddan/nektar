<script lang="ts">
  // The chosen model's sampling settings, in Settings under the model: they go with every request
  // for it, on any runner. An empty field keeps the runner's default, except the temperature,
  // where it keeps the one Settings has for every model.
  import type { Sampling } from './api'
  import { modelName } from './engine.svelte'
  import { sampling, saveSampling } from './sampling.svelte'
  import { settings } from './settings.svelte'
  import { fmt } from './util'

  let { model }: { model: string } = $props()

  type Key = keyof Sampling
  type Values = Record<Key, number | null>

  const fields: { key: Key; label: string; hint: string; min: number; max: number }[] = [
    { key: 'temperature', label: 'Temperature', hint: '0 to 2', min: 0, max: 2 },
    { key: 'top_k', label: 'Top-k', hint: 'tokens', min: 0, max: 1000 },
    { key: 'top_p', label: 'Top-p', hint: '0 to 1', min: 0, max: 1 },
    { key: 'min_p', label: 'Min-p', hint: '0 to 1', min: 0, max: 1 },
    { key: 'repetition_penalty', label: 'Repetition penalty', hint: '1: none', min: 0.01, max: 2 },
  ]

  const values = (saved: Sampling): Values => ({
    temperature: saved.temperature ?? null,
    top_k: saved.top_k ?? null,
    top_p: saved.top_p ?? null,
    min_p: saved.min_p ?? null,
    repetition_penalty: saved.repetition_penalty ?? null,
  })
  const initial = () => values(sampling.models[model] ?? {})

  let form = $state(initial())
  let error = $state('')
  let saving = $state(false)
  let saved = $state(false)

  const stored = $derived(values(sampling.models[model] ?? {}))
  // an emptied number field reads as undefined until it is typed in again
  const changed = $derived(fields.some(({ key }) => (form[key] ?? null) !== stored[key]))

  async function save(event: SubmitEvent) {
    event.preventDefault()
    error = ''
    saving = true
    try {
      const given = Object.fromEntries(fields.map(({ key }) => [key, form[key] ?? null]))
      await saveSampling(model, given as Values)
      form = initial()
      saved = true
    } catch (e) {
      error = e instanceof Error ? e.message : String(e)
    } finally {
      saving = false
    }
  }

  function reset() {
    form = initial()
    error = ''
    saved = false
  }
</script>

<form class="sampling" aria-label={'Sampling of ' + modelName(model)} onsubmit={save}>
  <div class="sampling__head">
    <span>Sampling for {modelName(model)}</span>
    <small>sent with each of its requests; empty: its runner's default</small>
  </div>
  <div class="sampling__fields">
    {#each fields as field (field.key)}
      <div class="field">
        <label for="sampling-{field.key}">{field.label} <small>{field.hint}</small></label>
        <input
          id="sampling-{field.key}"
          class="input"
          type="number"
          min={field.min}
          max={field.max}
          step={field.key === 'top_k' ? 1 : 'any'}
          placeholder={field.key === 'temperature' ? fmt(settings.temp) + ', as above' : 'default'}
          bind:value={form[field.key]}
          oninput={() => (saved = false)}
        />
      </div>
    {/each}
  </div>
  {#if error}<p class="notice" role="alert">{error}</p>{/if}
  <div class="row sampling__controls">
    <span class="sub">{saved ? 'Saved. Its next reply uses them.' : ''}</span>
    <button type="button" class="sbtn" disabled={!changed || saving} onclick={reset}>Reset</button>
    <button class="sbtn sbtn--primary" disabled={!changed || saving}>
      {saving ? 'Saving…' : 'Save'}
    </button>
  </div>
</form>

<style>
  .sampling {
    display: grid;
    gap: 12px;
    padding: 14px;
    border: 1px solid var(--line);
    border-radius: 12px;
  }
  .sampling__head {
    display: grid;
    gap: 2px;
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-soft);
  }
  .sampling__head small {
    font-size: 12px;
    font-weight: 400;
    color: var(--ink-muted);
  }
  .sampling__fields {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 12px;
  }
  .sampling__fields label {
    gap: 8px;
    white-space: nowrap;
  }
  .sampling__controls {
    justify-content: flex-end;
    align-items: center;
    gap: 8px;
  }
  .sampling__controls .sub {
    margin-right: auto;
  }
</style>
