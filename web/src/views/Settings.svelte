<script lang="ts">
  import { engine, refresh } from '../lib/engine.svelte'
  import { settings } from '../lib/settings.svelte'
  import { fmt, nf, pretty } from '../lib/util'

  let probing = $state(false)
  async function probe() {
    probing = true
    await refresh()
    probing = false
  }

  const h = $derived(engine.health)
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
              <option value={m.id}>{pretty(m.id)}</option>
            {/each}
          </select>
        </div>
        <div class="grid2">
          <div class="field">
            <span>Temperature <small>{fmt(settings.temp)}</small></span>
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
        <div class="field">
          <span>Reasoning</span>
          <div class="seg">
            <button aria-pressed={!settings.reason} onclick={() => (settings.reason = false)}>Off</button>
            <button aria-pressed={settings.reason} onclick={() => (settings.reason = true)}>On</button>
          </div>
        </div>
        <div class="field">
          <span>System prompt <small>sent first in every chat; empty: none</small></span>
          <textarea
            class="area"
            rows="5"
            spellcheck="false"
            placeholder="You are a helpful assistant..."
            bind:value={settings.sys}
          ></textarea>
        </div>
      </div>

      <div class="card form">
        <h2 class="h2">Connection</h2>
        <div class="row">
          <button class="sbtn" onclick={probe} disabled={probing}>Check again</button>
          <span class="status" data-ok={String(engine.online)}
            ><i></i>{engine.online ? `flm serve answers · ${h?.arch ?? ''}` : 'Not connected'}</span
          >
        </div>
        {#if !engine.online && engine.error}
          <p class="sub" style="margin:0">{engine.error}</p>
        {/if}
      </div>

      {#if h}
        <div class="card form">
          <h2 class="h2">System</h2>
          <div class="kv">
            <div><span>Context</span><b>{nf(h.context_tokens)}</b></div>
            <div><span>Replies done</span><b>{nf(h.scheduler.completed)}</b></div>
            <div><span>Stopped · failed</span><b>{nf(h.scheduler.cancelled)} · {nf(h.scheduler.failed)}</b></div>
            {#if h.system}
              <div><span>flm serve resident</span><b>{fmt(h.system.engine_rss_gb)} GB</b></div>
              <div><span>RAM free</span><b>{fmt(h.system.ram_avail_gb)} GB</b></div>
              <div><span>RAM total</span><b>{fmt(h.system.ram_total_gb)} GB</b></div>
            {/if}
          </div>
        </div>
      {/if}
    </div>
  </div>
</div>
