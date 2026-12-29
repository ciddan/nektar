<script lang="ts">
  // Settings' "Model": the chat's model and everything about how it runs and writes: the
  // temperature for models without their own, its longest reply, its own sampling, and for a
  // llama.cpp model its run options (the Models view has them too), reasoning, whether a long
  // conversation is compacted, and how many rounds of tool calls an answer has at least.
  import { COMPACT_AT } from './context.svelte'
  import { chosen, engine, modelName } from './engine.svelte'
  import LimitField from './LimitField.svelte'
  import LlamaRunOptions from './LlamaRunOptions.svelte'
  import { llama, loadLlama } from './llama-models.svelte'
  import ModelSampling from './ModelSampling.svelte'
  import { levelChoices } from './reasoning'
  import ReasoningPicker from './ReasoningPicker.svelte'
  import { sampling } from './sampling.svelte'
  import { settings } from './settings.svelte'
  import { fmt } from './util'

  const isLlama = $derived(chosen()?.runner === 'llama.cpp')
  // the chosen model as Nektar registered it, with its run options; none for one of
  // llama-server's own presets
  const registered = $derived(
    isLlama ? (llama.data?.models.find((m) => m.id === settings.model) ?? null) : null,
  )
  $effect(() => {
    if (isLlama && !llama.data && !llama.loading) void loadLlama()
  })

  // the chosen model's own temperature, which it uses in place of the one for every model
  const ownTemp = $derived(settings.model ? sampling.models[settings.model]?.temperature : null)
</script>

<div class="card form" id="model">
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
      <span
        >Temperature for every model <small
          >{fmt(settings.temp)}{#if ownTemp != null && settings.model}; {modelName(settings.model)} uses its own, {fmt(
              ownTemp,
            )}{:else}, unless a model has its own{/if}</small
        ></span
      >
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
  {#if registered}
    {#key registered.id}
      <LlamaRunOptions model={registered} panel />
    {/key}
  {/if}
  {#if levelChoices(chosen()?.reasoning).length || chosen()?.reasoning?.kind === 'always'}
    <div class="field">
      <span
        >Reasoning <small
          >for new chats: each chat keeps its own, chosen in the message box's + menu. The levels
          are the chosen model's own.</small
        ></span
      >
      <ReasoningPicker
        caps={chosen()?.reasoning}
        level={settings.reasoning}
        label="Reasoning for new chats"
        onchoose={(level) => (settings.reasoning = level)}
      />
    </div>
  {/if}
  <div class="field">
    <span
      >Auto-compaction <small
        >when a conversation fills {COMPACT_AT * 100}% of the context, the older messages are summarized
        before the next reply, and a long tool-calling reply makes room between its rounds. Off, a
        reply stops when the context is full; a click on the context meter in the top bar still
        compacts.</small
      ></span
    >
    <div class="seg" role="group" aria-label="Auto-compaction">
      <button aria-pressed={!settings.autoCompact} onclick={() => (settings.autoCompact = false)}>Off</button>
      <button aria-pressed={settings.autoCompact} onclick={() => (settings.autoCompact = true)}>On</button>
    </div>
  </div>
  <div class="grid2">
    <LimitField
      id="least-rounds"
      limit="leastRounds"
      label="Fewest rounds of tool calls"
      hint={({ least, most }) => `an answer, ${least} to ${most}; its tools may give it more`}
    />
    <LimitField
      id="steer-rounds"
      limit="steerRounds"
      label="Rounds a message adds"
      hint={({ most }) => `each time you steer an answer, up to ${most}`}
    />
  </div>
  <div class="field">
    <span>System prompts</span>
    <a class="settings-link" href="#prompts">Manage prompts…</a>
  </div>
</div>

<style>
  .range {
    width: 100%;
    accent-color: var(--accent);
  }
  .settings-link {
    color: var(--accent-text);
    text-underline-offset: 3px;
  }
</style>
