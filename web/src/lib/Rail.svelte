<script lang="ts">
  import Icon from './Icon.svelte'
  import PoseCanvas from './mascot/PoseCanvas.svelte'
  import { library } from './model-library.svelte'
  import { isPulling, pullPercent } from './pulls'
  import { go, route, type View } from './router.svelte'

  const items: { view: View; icon: string; tip: string }[] = [
    { view: 'chat', icon: 'chatb', tip: 'Chat' },
    { view: 'files', icon: 'files', tip: 'Files' },
    { view: 'prompts', icon: 'list', tip: 'Prompts' },
    { view: 'skills', icon: 'spark2', tip: 'Skills' },
    { view: 'documents', icon: 'layers', tip: 'Documents' },
    { view: 'models', icon: 'cube', tip: 'Models' },
    { view: 'monitor', icon: 'pulse', tip: 'Monitor' },
  ]

  const pull = $derived(isPulling(library.pull) ? library.pull : null)
  const progress = $derived(pull ? pullPercent(pull) : null)
</script>

<nav class="rail" aria-label="Sections">
  <!-- back to the chat, with its conversation: a bare #chat would start a new one -->
  <a
    class="rail__logo"
    href="#chat"
    title="Nektar"
    onclick={(event) => {
      event.preventDefault()
      go('chat')
    }}><PoseCanvas pose="stand" scale={2} /></a
  >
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
  .rail {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 12px 0;
    background: var(--bg);
    border-right: 1px solid var(--line-soft);
    z-index: 20;
  }
  .rail__logo {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    margin-bottom: 12px;
    border-radius: 12px;
  }
  /* PoseCanvas.svelte's canvas */
  .rail__logo :global(canvas) {
    width: 40px;
    height: 40px;
    image-rendering: pixelated;
  }
  .railbtn {
    position: relative;
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border: 0;
    border-radius: 12px;
    background: transparent;
    color: var(--ink-muted);
    cursor: pointer;
    transition:
      background var(--dur),
      color var(--dur);
  }
  .railbtn:hover {
    background: var(--surface-2);
    color: var(--ink);
  }
  .railbtn[aria-current='page'] {
    background: var(--surface-2);
    color: var(--accent-text);
  }
  .railbtn[aria-current='page']::before {
    content: '';
    position: absolute;
    left: -7px;
    top: 10px;
    bottom: 10px;
    width: 3px;
    border-radius: 0 3px 3px 0;
    background: var(--accent-text);
  }
  /* the button's name, shown beside it on hover */
  .railbtn::after {
    content: attr(data-tip);
    position: absolute;
    left: calc(100% + 12px);
    top: 50%;
    transform: translateY(-50%) translateX(-4px);
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--ink);
    color: var(--bg);
    font-size: 12.5px;
    font-weight: 600;
    white-space: nowrap;
    opacity: 0;
    pointer-events: none;
    transition:
      opacity 0.12s,
      transform 0.12s;
    z-index: 40;
  }
  .railbtn:hover::after {
    opacity: 1;
    transform: translateY(-50%);
  }
  .rail__spacer {
    flex: 1;
  }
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
