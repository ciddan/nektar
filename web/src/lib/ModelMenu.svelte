<script lang="ts">
  // The installed models, to pick one. Shown under the empty chat's picker and under the top bar's chip.
  import { engine } from './engine.svelte'
  import { go } from './router.svelte'
  import { mascotAct } from './mascot/mascot'
  import { settings } from './settings.svelte'
  import { nf, pretty } from './util'

  let { open, top = false, onpick }: { open: boolean; top?: boolean; onpick: () => void } = $props()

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

<div class="menu" class:menu--top={top} class:open>
  {#if !engine.online}
    <div class="menu__foot" style="border:0;margin:0">
      <span>flm serve is not answering</span>
      <a href="#settings" onclick={(e) => navigate(e, 'settings')}>Settings</a>
    </div>
  {:else}
    {#each engine.models as m (m.id)}
      <button class="menu__item" onclick={() => pick(m.id)}>
        <span class="menu__icon">{pretty(m.id)[0] ?? '?'}</span>
        <span class="menu__text">
          <b>{pretty(m.id)}</b>
          <small>
            chat{m.input_modalities?.includes('image') ? ' · reads images' : ''}{m.context_length
              ? ' · context ' + nf(m.context_length)
              : ''}
          </small>
        </span>
        {#if m.id === settings.model}<span class="badge badge--accent">in use</span>{/if}
      </button>
    {:else}
      <div class="menu__foot" style="border:0;margin:0">
        <span>No installed models.</span>
      </div>
    {/each}
  {/if}
  <div class="menu__foot">
    <a href="#models" onclick={(e) => navigate(e, 'models')}>Manage models…</a>
    {#if engine.online && engine.models.length}
      <span>{engine.models.length} {engine.models.length === 1 ? 'model' : 'models'}</span>
    {/if}
  </div>
</div>
