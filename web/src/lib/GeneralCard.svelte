<script lang="ts">
  // Settings' "General": the theme, the hummingbird, how long deleted chats wait in the bin, the
  // shortcuts of the message box's + menu, and in the desktop app the server it shows.
  import AliasField from './AliasField.svelte'
  import { inApp } from './desktop'
  import ServerSetting from './ServerSetting.svelte'
  import { BIN_DAYS, settings, within } from './settings.svelte'
  import { MENU_ITEMS } from './shortcuts.svelte'

  function setBinDays(input: HTMLInputElement) {
    settings.binDays = within(input.valueAsNumber, BIN_DAYS)
    input.value = String(settings.binDays)
  }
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
  <div class="field">
    <label for="bin-days"
      >Deleted chats stay in the bin <small>days, {BIN_DAYS.least} to {BIN_DAYS.most}</small></label
    >
    <input
      id="bin-days"
      class="input"
      type="number"
      min={BIN_DAYS.least}
      max={BIN_DAYS.most}
      value={settings.binDays}
      onchange={(e) => setBinDays(e.currentTarget)}
    />
  </div>
  <fieldset class="shortcuts">
    <legend>Shortcuts</legend>
    <p class="sub">Typed after / in the message box, each chooses its + menu item.</p>
    {#each MENU_ITEMS as item (item.target)}
      <AliasField target={item.target} label={item.name} />
    {/each}
  </fieldset>
  {#if inApp}<ServerSetting />{/if}
</div>

<style>
  .shortcuts {
    display: grid;
    gap: 12px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .shortcuts legend {
    padding: 0;
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-soft);
  }
  .shortcuts .sub {
    margin: -6px 0 0;
    font-size: 12px;
  }
</style>
