<script lang="ts">
  import Icon from './Icon.svelte'
  import PoseCanvas from './mascot/PoseCanvas.svelte'
  import { isActive, library, pullPercent } from './model-library.svelte'
  import { go, route, type View } from './router.svelte'

  const items: { view: View; icon: string; tip: string }[] = [
    { view: 'chat', icon: 'chatb', tip: 'Chat' },
    { view: 'prompts', icon: 'list', tip: 'Prompts' },
    { view: 'models', icon: 'cube', tip: 'Models' },
    { view: 'monitor', icon: 'pulse', tip: 'Monitor' },
  ]

  const pull = $derived(isActive(library.pull) ? library.pull : null)
  const progress = $derived(pull ? pullPercent(pull) : null)
</script>

<nav class="rail" aria-label="Sections">
  <a class="rail__logo" href="#chat" title="Nektar"><PoseCanvas pose="stand" scale={2} /></a>
  {#each items as item (item.view)}
    <button
      class="railbtn"
      data-tip={item.view === 'models' && pull ? 'Models · Downloading' : item.tip}
      aria-label={item.tip}
      aria-current={route.view === item.view ? 'page' : undefined}
      onclick={() => go(item.view)}
    >
      <Icon name={item.icon} />
      {#if item.view === 'models' && pull}
        <span class="rail-progress" aria-hidden="true">{progress === null ? '…' : progress + '%'}</span>
      {/if}
    </button>
  {/each}
  <span class="rail__spacer"></span>
  <button
    class="railbtn"
    data-tip="Settings"
    aria-label="Settings"
    aria-current={route.view === 'settings' ? 'page' : undefined}
    onclick={() => go('settings')}><Icon name="gear" /></button
  >
</nav>

<style>
  .rail-progress {
    position: absolute;
    right: -3px;
    bottom: -1px;
    padding: 1px 5px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--accent-text);
    font-size: 10px;
    line-height: 1.3;
    font-variant-numeric: tabular-nums;
  }
</style>
