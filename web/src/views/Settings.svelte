<script lang="ts">
  // Settings: an overview of its sections, a tile each with how it stands, and the machine's
  // figures. A tile opens its section's card in a drawer, at `#settings/<id>`.
  import { onMount } from 'svelte'
  import AppsCard from '../lib/AppsCard.svelte'
  import { loadApps } from '../lib/client-apps.svelte'
  import ComfyCard from '../lib/ComfyCard.svelte'
  import DiskUseCard from '../lib/DiskUseCard.svelte'
  import { loadDiskUse } from '../lib/disk-use.svelte'
  import DocumentsCard from '../lib/DocumentsCard.svelte'
  import { engine, refresh } from '../lib/engine.svelte'
  import FlmServeCard from '../lib/FlmServeCard.svelte'
  import { loadServe } from '../lib/flm-serve.svelte'
  import GeneralCard from '../lib/GeneralCard.svelte'
  import Icon from '../lib/Icon.svelte'
  import LlamaServeCard from '../lib/LlamaServeCard.svelte'
  import KokoroServeCard from '../lib/KokoroServeCard.svelte'
  import { loadKokoroServe } from '../lib/kokoro-serve.svelte'
  import { loadLlamaServe } from '../lib/llama-serve.svelte'
  import MemoriesCard from '../lib/MemoriesCard.svelte'
  import { loadMemories } from '../lib/memories.svelte'
  import ModelCard from '../lib/ModelCard.svelte'
  import RemoteApiCard from '../lib/RemoteApiCard.svelte'
  import { loadRemote } from '../lib/remote-api.svelte'
  import { closeSection, openSection, route } from '../lib/router.svelte'
  import { runnerInfo } from '../lib/runners'
  import RunPodCard from '../lib/RunPodCard.svelte'
  import { loadRunPod } from '../lib/runpod.svelte'
  import { loadSampling } from '../lib/sampling.svelte'
  import SandboxCard from '../lib/SandboxCard.svelte'
  import { buildIfWanted, loadSandbox, stopFollowing } from '../lib/sandbox.svelte'
  import { settingsSections } from '../lib/settings-sections'
  import SettingsDrawer from '../lib/SettingsDrawer.svelte'
  import TelemetryCard from '../lib/TelemetryCard.svelte'
  import { loadTelemetry } from '../lib/telemetry.svelte'
  import { fmt, nf } from '../lib/util'
  import { loadWebProviders } from '../lib/web-providers.svelte'
  import WebSearchCard from '../lib/WebSearchCard.svelte'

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

  const sections = $derived(settingsSections())
  /** the section the address opens, once it's there */
  const open = $derived(sections.find((s) => s.id === route.section))

  // what the tiles show; a sandbox Running code wants is built as Settings opens, since
  // a new Nektar can want an image of a new tag
  onMount(() => {
    void loadServe()
    void loadLlamaServe()
    void loadKokoroServe()
    void loadRemote()
    void loadRunPod()
    void loadSampling()
    void loadWebProviders()
    void loadApps()
    void loadMemories()
    void loadDiskUse()
    void loadTelemetry()
    void loadSandbox().then(buildIfWanted)
    return stopFollowing
  })
</script>

<div class="settings">
  <div class="page__body">
    <div class="wrap">
      <div class="row connection">
        {#if !engine.online}
          <span class="status" data-ok="false"><i></i>Not connected</span>
        {:else}
          {#each answering as r (r.name)}
            <span class="status" data-ok={String(r.answers)} data-problem={String(!r.answers)}
              ><i></i>{r.name} {r.answers ? 'answers' : "doesn't answer"}</span
            >
          {/each}
        {/if}
        <button class="sbtn" onclick={probe} disabled={probing}>Check again</button>
      </div>
      {#if !engine.online && engine.error}
        <p class="sub" style="margin:0">{engine.error}</p>
      {/if}

      <div class="tiles">
        {#each sections as section (section.id)}
          <!-- named by its title alone, and described by how it stands -->
          <button
            class="tile"
            data-health={section.health}
            aria-haspopup="dialog"
            aria-label={section.title}
            aria-describedby="tile-{section.id}-text tile-{section.id}-detail"
            onclick={() => openSection(section.id)}
          >
            <span class="tile__group">{section.group}</span>
            <span class="tile__title">{section.title}<Icon name="chev" size="sm" /></span>
            <span class="tile__text" id="tile-{section.id}-text">
              {#if section.health}<i></i>{/if}
              {section.text}
            </span>
            {#if section.detail}
              <span class="tile__detail" id="tile-{section.id}-detail">{section.detail}</span>
            {/if}
          </button>
        {/each}
      </div>

      {#if h}
        <section class="card form" aria-labelledby="system-title">
          <h2 class="h2" id="system-title">System</h2>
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
        </section>
      {/if}
    </div>
  </div>

  {#if open}
    <SettingsDrawer section={open} onclose={closeSection}>
      {#if open.id === 'general'}
        <GeneralCard />
      {:else if open.id === 'model'}
        <ModelCard />
      {:else if open.id === 'memories'}
        <MemoriesCard />
      {:else if open.id === 'disk-use'}
        <DiskUseCard />
      {:else if open.id === 'web-search'}
        <WebSearchCard />
      {:else if open.id === 'advanced-tools'}
        <SandboxCard />
      {:else if open.id === 'documents'}
        <DocumentsCard />
      {:else if open.id === 'remote-api'}
        <RemoteApiCard />
      {:else if open.id === 'flm-serve'}
        <FlmServeCard />
      {:else if open.id === 'llama-serve'}
        <LlamaServeCard />
      {:else if open.id === 'speech'}
        <KokoroServeCard />
      {:else if open.id === 'comfyui'}
        <ComfyCard />
      {:else if open.id === 'runpod'}
        <RunPodCard />
      {:else if open.id === 'apps'}
        <AppsCard />
      {:else if open.id === 'telemetry'}
        <TelemetryCard />
      {/if}
    </SettingsDrawer>
  {/if}
</div>

<style>
  /* the drawer covers this, and not the rail or the top bar */
  .settings {
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }
  .connection {
    justify-content: flex-end;
    gap: 10px 18px;
  }
  .status[data-problem='true'] {
    color: var(--warn-text);
  }
  .status[data-problem='true'] i {
    background: var(--warn-text);
    box-shadow: 0 0 0 4px var(--warn-tint);
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 14px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    min-height: 132px;
    padding: 16px 18px;
    border: 1px solid var(--line);
    border-radius: 16px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition:
      border-color var(--dur) var(--ease),
      background var(--dur) var(--ease);
  }
  .tile:hover {
    border-color: var(--ink-muted);
  }
  .tile[data-health='problem'] {
    border-color: color-mix(in srgb, var(--warn-text) 55%, transparent);
  }
  .tile__group {
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    color: var(--ink-muted);
  }
  .tile__title {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 16.5px;
    font-weight: 700;
  }
  .tile__title :global(.ic) {
    flex: none;
    color: var(--ink-muted);
    transform: rotate(-90deg);
  }
  .tile__text {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    font-size: 13px;
    line-height: 1.4;
    color: var(--ink-soft);
    overflow-wrap: anywhere;
  }
  .tile__text i {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ink-muted);
    translate: 0 -1px;
  }
  .tile[data-health='ok'] .tile__text i {
    background: var(--accent);
    box-shadow: 0 0 0 4px var(--accent-tint);
  }
  .tile[data-health='problem'] .tile__text {
    color: var(--warn-text);
  }
  .tile[data-health='problem'] .tile__text i {
    background: var(--warn-text);
    box-shadow: 0 0 0 4px var(--warn-tint);
  }
  .tile__detail {
    margin-top: auto;
    font-size: 12.5px;
    line-height: 1.4;
    color: var(--ink-muted);
  }
  .kv {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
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
</style>
