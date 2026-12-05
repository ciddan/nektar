<script lang="ts">
  import Icon from './Icon.svelte'
  import PoseCanvas from './mascot/PoseCanvas.svelte'
  import { go, route, type View } from './router.svelte'

  const items: { view: View; icon: string; tip: string }[] = [
    { view: 'chat', icon: 'chatb', tip: 'Chat' },
    { view: 'prompts', icon: 'list', tip: 'Prompts' },
    { view: 'monitor', icon: 'pulse', tip: 'Monitor' },
  ]
</script>

<nav class="rail" aria-label="Sections">
  <a class="rail__logo" href="#chat" title="Nektar"><PoseCanvas pose="stand" scale={2} /></a>
  {#each items as item (item.view)}
    <button
      class="railbtn"
      data-tip={item.tip}
      aria-label={item.tip}
      aria-current={route.view === item.view ? 'page' : undefined}
      onclick={() => go(item.view)}><Icon name={item.icon} /></button
    >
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
