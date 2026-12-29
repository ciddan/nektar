<script lang="ts">
  // The installed models, to pick one. Shown under the empty chat's picker, under the top bar's chip,
  // and in the chat's settings sheet on a phone (ChatSheet.svelte).
  // With models on more than one runner, each runner's are under its own heading.
  import type { Model } from './models-api'
  import type { Runner } from './server-types'
  import { NO_RUNNER, engine, modelName } from './engine.svelte'
  import { go } from './router.svelte'
  import { mascotAct } from './mascot/mascot'
  import { settings } from './settings.svelte'
  import { nf } from './util'

  let {
    open,
    top = false,
    sheet = false,
    onpick,
  }: { open: boolean; top?: boolean; sheet?: boolean; onpick: () => void } = $props()

  const modelsOf = (key: Runner) => engine.models.filter((m) => (m.runner ?? 'flm') === key)
  const groups = $derived.by(() => {
    const remoteName = modelsOf('remote')[0]?.runner_name ?? 'Remote API'
    const runners: { key: Runner; title: string }[] = [
      { key: 'flm', title: 'NPU · FastFlowLM' },
      { key: 'llama.cpp', title: 'llama.cpp' },
      { key: 'remote', title: `${remoteName} · remote` },
    ]
    const all = runners.map((r) => ({ ...r, models: modelsOf(r.key) })).filter((g) => g.models.length)
    // one runner: no headings
    return all.length > 1 ? all : [{ key: 'flm' as Runner, title: '', models: engine.models }]
  })

  function details(m: Model) {
    const parts = ['chat']
    if (m.input_modalities?.includes('image')) parts.push('reads images')
    if (m.context_length) parts.push('context ' + nf(m.context_length))
    if (m.runner === 'llama.cpp' && m.loaded === false) parts.push('loads on first reply')
    return parts.join(' · ')
  }

  function pick(id: string) {
    if (id !== settings.model) mascotAct('flap')
    settings.model = id
    onpick()
  }

  function navigate(e: Event, view: 'settings' | 'models') {
    e.preventDefault()
    onpick()
    go(view)
  }
</script>

<div class="menu" class:menu--top={top} class:menu--sheet={sheet} class:open>
  {#if !engine.online}
    <div class="menu__foot" style="border:0;margin:0">
      <span>{NO_RUNNER}</span>
      <a href="#settings" onclick={(e) => navigate(e, 'settings')}>Settings</a>
    </div>
  {:else}
    {#each groups as g (g.key)}
      {#if g.title}<div class="menu__group">{g.title}</div>{/if}
      {#each g.models as m (m.id)}
        <button class="menu__item" onclick={() => pick(m.id)}>
          <span class="menu__icon" data-runner={m.runner ?? 'flm'}>{modelName(m.id)[0] ?? '?'}</span>
          <span class="menu__text">
            <b>{modelName(m.id)}</b>
            <small>{details(m)}</small>
          </span>
          {#if m.id === settings.model}<span class="badge badge--accent">in use</span>{/if}
        </button>
      {/each}
    {/each}
    {#if !engine.models.length}
      <div class="menu__foot" style="border:0;margin:0">
        <span>No installed models.</span>
      </div>
    {/if}
  {/if}
  <div class="menu__foot">
    <a href="#models" onclick={(e) => navigate(e, 'models')}>Manage models…</a>
    {#if engine.online && engine.models.length}
      <span>{engine.models.length} {engine.models.length === 1 ? 'model' : 'models'}</span>
    {/if}
  </div>
</div>

<style>
  /* each model's letter edged in its runner's colour, as the top bar's chip is (TopBar.svelte) */
  .menu__icon[data-runner='flm'] {
    border-color: color-mix(in srgb, var(--add) 55%, var(--line));
  }
  .menu__icon[data-runner='llama.cpp'] {
    border-color: color-mix(in srgb, var(--accent) 55%, var(--line));
  }
  .menu__icon[data-runner='remote'] {
    border-color: color-mix(in srgb, var(--info) 55%, var(--line));
  }
</style>
