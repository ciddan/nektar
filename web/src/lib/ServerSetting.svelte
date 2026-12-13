<script lang="ts">
  // Settings' "Remote server", in the desktop app only: the window opens on Nektar on another
  // machine (its chats, models and skills) instead of this computer's own. The app keeps the
  // choice and starts again with it (src-tauri/src/remote.rs).
  import { onMount } from 'svelte'
  import { serverSetting, switchServer, type ServerSetting } from './desktop'
  import { isRemote } from './mascot/palette'

  let saved = $state<ServerSetting | null>(null)
  let remote = $state(false)
  let address = $state('')
  let busy = $state(false)
  let problem = $state('')

  const hostname = document.documentElement.dataset.hostname
  const shows = isRemote() ? `Nektar on ${hostname ?? 'another machine'}` : "this computer's Nektar"

  /** what Connect would change */
  const changed = $derived(
    !!saved && (remote !== saved.remote || (remote && address.trim() !== saved.address)),
  )

  onMount(() => {
    serverSetting().then(
      (setting) => {
        saved = setting
        remote = setting.remote
        address = setting.address
      },
      (why) => (problem = String(why)),
    )
  })

  async function connect() {
    busy = true
    problem = ''
    try {
      // the app starts again with it, so the page goes with it
      await switchServer(remote, address)
    } catch (why) {
      problem = String(why)
      busy = false
    }
  }
</script>

<div class="field" id="remote-server">
  <span>Remote server <small>Nektar on another machine: its chats, models and skills, in place of this one's</small></span>
  <div class="seg" role="group" aria-label="Remote server">
    <button aria-pressed={!remote} disabled={busy || !!saved?.env} onclick={() => (remote = false)}>Off</button>
    <button aria-pressed={remote} disabled={busy || !!saved?.env} onclick={() => (remote = true)}>On</button>
  </div>
</div>
<div class="field">
  <label for="remote-server-address">Address <small>as its reverse proxy serves it</small></label>
  <div class="row address-row">
    <input
      id="remote-server-address"
      class="input"
      spellcheck="false"
      autocomplete="off"
      placeholder="https://nektar.example.dev"
      bind:value={address}
      disabled={!remote || busy || !!saved?.env}
      onkeydown={(e) => {
        if (e.key === 'Enter' && changed) void connect()
      }}
    />
    <button class="sbtn" disabled={!changed || busy} onclick={connect}>
      {#if busy}Checking…{:else if remote}Connect{:else}Use this computer{/if}
    </button>
  </div>
  <small class="sub">
    This window shows {shows}.
    {#if changed && !busy}Nektar starts again on the new one.{/if}
  </small>
  {#if saved?.env != null}
    <small class="sub">NEKTAR_SERVER sets it ({saved.env || "this computer's"}), in place of this setting</small>
  {/if}
  {#if problem}<p class="serve-problem">{problem}</p>{/if}
</div>

<style>
  .address-row {
    flex-wrap: nowrap;
  }
  .address-row .input {
    flex: 1;
    min-width: 0;
  }
</style>
