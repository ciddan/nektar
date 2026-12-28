<script lang="ts">
  // Settings' "General": the theme, the hummingbird, how long deleted chats wait in the bin, how
  // many recent chats Ctrl+Tab switches between, the shortcuts of the message box's + menu, and in
  // the desktop app the server it shows.
  import AliasField from './AliasField.svelte'
  import { inApp } from './desktop'
  import LimitField from './LimitField.svelte'
  import ServerSetting from './ServerSetting.svelte'
  import { settings } from './settings.svelte'
  import { MENU_ITEMS } from './shortcuts.svelte'

  /** The chats past the number kept go at once. */
  function trimRecent() {
    if (settings.recentChats.length > settings.recentKept)
      settings.recentChats = settings.recentChats.slice(0, settings.recentKept)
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
  <LimitField
    id="bin-days"
    limit="binDays"
    label="Deleted chats stay in the bin"
    hint={({ least, most }) => `days, ${least} to ${most}`}
  />
  <LimitField
    id="recent-kept"
    limit="recentKept"
    label="Recent chats to switch between"
    hint={({ least, most }) => `with Ctrl+Tab, ${least} to ${most}`}
    onchanged={trimRecent}
  />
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
