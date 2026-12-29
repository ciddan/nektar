<script lang="ts">
  // A llama.cpp model's run options, under its row in the Models view and, for the chosen model,
  // in Settings → Model: its context, its KV cache, the GPU or the CPU, speculative decoding with
  // its draft, and other llama-server options. Saving rewrites its preset, which llama-server
  // reads at once.
  import type { LlamaModel, LlamaRunOptions } from './llama-models-api'
  import type { KvCache } from './server-types'
  import { llama, setOptions } from './llama-models.svelte'
  import { nf, errorMessage } from './util'

  /** `panel`: open, in a box with a heading, as Settings → Model shows it beside the sampling;
   * otherwise folded under "Run options", as the Models view shows it under each model */
  let { model, panel = false }: { model: LlamaModel; panel?: boolean } = $props()

  /** The options this form sets: the server's listing has more. */
  const fields = ['context', 'kv_cache', 'device', 'speculative', 'extra_args'] as const

  const copy = (options: LlamaRunOptions): LlamaRunOptions => ({
    context: options.context,
    kv_cache: options.kv_cache,
    device: options.device,
    speculative: options.speculative,
    extra_args: options.extra_args,
  })
  const initial = () => copy(model.options)

  let form = $state(initial())
  let error = $state('')
  let saved = $state(false)

  const draft = $derived(model.files.find((f) => f.role === 'draft'))
  const draftName = $derived(draft?.path.split('/').pop() ?? '')
  /** with no draft model, a model whose file holds its own drafter (MTP) */
  const draftsItself = $derived(!draft && !!model.facts.drafter)
  const largest = $derived(model.facts.context_length ?? 1 << 20)
  const changed = $derived(fields.some((field) => form[field] !== model.options[field]))

  const kvCaches: { value: KvCache; label: string }[] = [
    { value: 'f16', label: '16-bit' },
    { value: 'q8_0', label: '8-bit, half the memory' },
    { value: 'q4_0', label: '4-bit, a quarter' },
  ]

  async function save(event: SubmitEvent) {
    event.preventDefault()
    error = ''
    saved = false
    try {
      const now = await setOptions(model.id, copy(form))
      form = copy(now.options)
      saved = true
    } catch (e) {
      error = errorMessage(e)
    }
  }

  function reset() {
    form = initial()
    error = ''
    saved = false
  }
</script>

{#snippet optionsForm()}
  <form class="options-form" aria-label={'Run options of ' + model.name} onsubmit={save}>
    <div class="field">
      <label for="{model.id}-context">
        Context <small>tokens, up to {nf(largest)}</small>
      </label>
      <input
        id="{model.id}-context"
        class="input"
        type="number"
        min="512"
        max={largest}
        step="1"
        required
        bind:value={form.context}
        oninput={() => (saved = false)}
      />
    </div>
    <div class="field">
      <label for="{model.id}-kv">KV cache <small>for the context</small></label>
      <select
        id="{model.id}-kv"
        class="select"
        bind:value={form.kv_cache}
        onchange={() => (saved = false)}
      >
        {#each kvCaches as kv (kv.value)}
          <option value={kv.value}>{kv.label}</option>
        {/each}
      </select>
    </div>
    <div class="field">
      <label for="{model.id}-device">Runs on</label>
      <select
        id="{model.id}-device"
        class="select"
        bind:value={form.device}
        onchange={() => (saved = false)}
      >
        <option value="gpu">The GPU</option>
        <option value="cpu">The CPU only</option>
      </select>
    </div>
    {#if draft || draftsItself}
      <label class="check speculative">
        <input type="checkbox" bind:checked={form.speculative} onchange={() => (saved = false)} />
        <span>
          Speculative decoding {draftsItself ? 'with its own drafter (MTP)' : 'with ' + draftName}
          <small>Its guesses speed up writing code; prose gains little.</small>
        </span>
      </label>
    {/if}
    <div class="field extra">
      <label for="{model.id}-extra">
        Extra arguments <small>other llama-server options, as in a shell</small>
      </label>
      <input
        id="{model.id}-extra"
        class="input"
        spellcheck="false"
        placeholder="--mlock"
        bind:value={form.extra_args}
        oninput={() => (saved = false)}
      />
    </div>
    {#if error}<p class="notice" role="alert">{error}</p>{/if}
    <div class="row controls">
      <span class="sub">
        {#if saved}
          Saved. llama-server runs it this way from its next load.
        {:else}
          Saving unloads the model if it's loaded.
        {/if}
      </span>
      <button type="button" class="sbtn" disabled={!changed || llama.working} onclick={reset}>
        Reset
      </button>
      <button class="sbtn sbtn--primary" disabled={!changed || llama.working}>
        {llama.working ? 'Saving…' : 'Save'}
      </button>
    </div>
  </form>
{/snippet}

{#if panel}
  <section class="run-panel" aria-label={'Run options for ' + model.name}>
    <div class="run-panel__head">
      <span>Run options for {model.name}</span>
      <small>llama.cpp reads them when it loads the model; the Models view has them too</small>
    </div>
    {@render optionsForm()}
  </section>
{:else}
  <details class="run-options">
    <summary>Run options</summary>
    {@render optionsForm()}
  </details>
{/if}

<style>
  .run-options {
    grid-column: 2 / -1;
  }
  .run-options > summary {
    cursor: pointer;
    width: fit-content;
    color: var(--ink-soft);
    font-size: 13px;
    font-weight: 600;
  }
  .options-form {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 14px;
    margin-top: 12px;
  }
  .options-form label {
    gap: 8px;
  }
  .run-panel {
    display: grid;
    gap: 0;
    padding: 14px;
    border: 1px solid var(--line);
    border-radius: 12px;
  }
  .run-panel__head {
    display: grid;
    gap: 2px;
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-soft);
  }
  .run-panel__head small {
    font-size: 12px;
    font-weight: 400;
    color: var(--ink-muted);
  }
  .speculative,
  .extra,
  .options-form > .notice,
  .controls {
    grid-column: 1 / -1;
  }
  .check {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    font-size: 14px;
  }
  .check small {
    display: block;
    color: var(--ink-muted);
    font-size: 12px;
  }
  .controls {
    justify-content: flex-end;
    align-items: center;
    gap: 8px;
  }
  .controls .sub {
    margin-right: auto;
  }
  @media (max-width: 720px) {
    .options-form {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
