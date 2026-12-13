<script lang="ts">
  import { onMount } from 'svelte'
  import { COMPACT_AT } from '../lib/context.svelte'
  import { inApp } from '../lib/desktop'
  import { engine, modelName, refresh } from '../lib/engine.svelte'
  import ComfyCard from '../lib/ComfyCard.svelte'
  import FlmServeCard from '../lib/FlmServeCard.svelte'
  import { loadServe } from '../lib/flm-serve.svelte'
  import LlamaServeCard from '../lib/LlamaServeCard.svelte'
  import ModelSampling from '../lib/ModelSampling.svelte'
  import { loadLlamaServe } from '../lib/llama-serve.svelte'
  import RemoteApiCard from '../lib/RemoteApiCard.svelte'
  import { loadRemote } from '../lib/remote-api.svelte'
  import { runnerInfo } from '../lib/runners'
  import { loadSampling, sampling } from '../lib/sampling.svelte'
  import { settings } from '../lib/settings.svelte'
  import SandboxCard from '../lib/SandboxCard.svelte'
  import ServerSetting from '../lib/ServerSetting.svelte'
  import WebSearchCard from '../lib/WebSearchCard.svelte'
  import { fmt, nf } from '../lib/util'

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

  // what the runners' cards show: each is there once the server has answered for it
  onMount(() => {
    void loadServe()
    void loadLlamaServe()
    void loadRemote()
    void loadSampling()
  })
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
        {#if inApp}<ServerSetting />{/if}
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

      <RemoteApiCard />

      <FlmServeCard />

      <LlamaServeCard />

      <ComfyCard />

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
</style>
