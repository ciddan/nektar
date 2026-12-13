<script lang="ts">
  // Settings' "Model": the chat's model and how it writes: its temperature, its longest reply,
  // its own sampling, reasoning, and whether a long conversation is compacted.
  import { COMPACT_AT } from './context.svelte'
  import { engine, modelName } from './engine.svelte'
  import ModelSampling from './ModelSampling.svelte'
  import { sampling } from './sampling.svelte'
  import { settings } from './settings.svelte'
  import { fmt } from './util'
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
