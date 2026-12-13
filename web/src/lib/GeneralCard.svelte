<script lang="ts">
  // Settings' "General": the theme, the hummingbird, and in the desktop app the server it shows.
  import { inApp } from './desktop'
  import ServerSetting from './ServerSetting.svelte'
  import { settings } from './settings.svelte'
</script>

<div class="card form" id="general">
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
