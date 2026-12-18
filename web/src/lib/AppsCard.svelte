<script lang="ts">
  // Settings' "Apps": other programs, such as Loom, each with a key it sends as
  // `Authorization: Bearer nk_...`. Every caller of /apps needs one, and so does any caller of
  // the API from another machine; Nektar's own page never does. A key is shown once, when it's
  // made: only its last four characters are kept to tell it apart.
  import {
    addApp,
    clientApps,
    lastUsedText,
    removeApp,
    renameApp,
    renewKey,
  } from './client-apps.svelte'
  import CopyButton from './CopyButton.svelte'
  import { APP_PICTURE_MB, APP_PICTURE_MINUTES, settings, within } from './settings.svelte'
  import { skills } from './skills.svelte'

  let newName = $state('')
  /** an app whose delete, or new key, waits for a second click */
  let confirming = $state<{ id: string; what: 'delete' | 'key' } | null>(null)

  const list = $derived(clientApps.list ?? [])

  async function add() {
    if (await addApp(newName)) newName = ''
  }

  const skillCount = (n: number) => (n === 1 ? '1 skill' : `${n} skills`)

  /** the names of the skills offered to an app */
  function skillNames(ids: string[]): string {
    return ids.map((id) => skills.items.find((s) => s.id === id)?.name ?? id).join(', ')
  }

  async function confirm() {
    const asked = confirming
    confirming = null
    if (!asked) return
    if (asked.what === 'delete') await removeApp(asked.id)
    else await renewKey(asked.id)
  }
</script>

<div class="card form" id="apps">
  <h2 class="h2">Apps</h2>
  <p class="sub" style="margin:0">
    Other programs, such as Loom, prove who they are with a key. Every program that runs a skill's workflows needs
    one, and so does anything that uses Nektar's API from another machine. Nektar's own page never does. A skill's
    workflows are offered to an app in the skill library.
  </p>
  {#if clientApps.error}<p class="serve-problem">{clientApps.error}</p>{/if}

  {#if clientApps.shown}
    {@const shown = clientApps.shown}
    <div class="key-shown" role="status">
      <p>
        <b>{list.find((a) => a.id === shown.id)?.name ?? 'The app'}'s key.</b> Copy it now: it won't be shown again.
      </p>
      <div class="row key-row">
        <code class="key">{shown.key}</code>
        <CopyButton text={shown.key} title="Copy the key" />
      </div>
      <button class="sbtn" onclick={() => (clientApps.shown = null)}>Done</button>
    </div>
  {/if}

  {#if list.length === 0}
    <p class="sub" style="margin:0">No apps yet.</p>
  {/if}
  <ul class="apps">
    {#each list as app (app.id)}
      <li class="app">
        <div class="app__head">
          <input
            class="input app__name"
            aria-label="Name of {app.name}"
            value={app.name}
            disabled={clientApps.busy}
            onchange={(e) => {
              const name = e.currentTarget.value.trim()
              if (name && name !== app.name) void renameApp(app.id, name)
              else e.currentTarget.value = app.name
            }}
          />
          <span class="sub">key …{app.keyHint}</span>
        </div>
        <p class="sub app__meta">
          {lastUsedText(app)} ·
          {#if app.skills.length}
            <span title={skillNames(app.skills)}>{skillCount(app.skills.length)}: {skillNames(app.skills)}</span>
          {:else}
            no skills offered
          {/if}
        </p>
        {#if confirming?.id === app.id}
          <div class="row confirm">
            <span class="sub">
              {#if confirming.what === 'delete'}
                Delete {app.name}? Its key stops working{app.skills.length ? ', and its skills are no longer offered to it' : ''}.
              {:else}
                Make a new key for {app.name}? The old one stops working at once.
              {/if}
            </span>
            <button class="sbtn" disabled={clientApps.busy} onclick={confirm}>
              {confirming.what === 'delete' ? 'Delete' : 'New key'}
            </button>
            <button class="sbtn" onclick={() => (confirming = null)}>Cancel</button>
          </div>
        {:else}
          <div class="row">
            <button class="sbtn" disabled={clientApps.busy} onclick={() => (confirming = { id: app.id, what: 'key' })}>
              New key
            </button>
            <button
              class="sbtn"
              disabled={clientApps.busy}
              onclick={() => (confirming = { id: app.id, what: 'delete' })}
            >
              Delete
            </button>
          </div>
        {/if}
      </li>
    {/each}
  </ul>

  <h3 class="part">Pictures apps send</h3>
  <p class="sub" style="margin:0">
    An app sends a picture for a workflow to start from, such as Loom's portrait to cut out. Nektar keeps it for a
    while after it was last sent or used, so a retry needn't send it again, then deletes it.
  </p>
  <div class="row limits">
    <div class="field">
      <label for="app-picture-minutes">Kept for <small>minutes, {APP_PICTURE_MINUTES.least} to {APP_PICTURE_MINUTES.most}</small></label>
      <input
        id="app-picture-minutes"
        class="input"
        type="number"
        min={APP_PICTURE_MINUTES.least}
        max={APP_PICTURE_MINUTES.most}
        value={settings.appPictureMinutes}
        onchange={(e) => {
          settings.appPictureMinutes = within(e.currentTarget.valueAsNumber, APP_PICTURE_MINUTES)
          e.currentTarget.value = String(settings.appPictureMinutes)
        }}
      />
    </div>
    <div class="field">
      <label for="app-picture-mb">Largest picture <small>MB, up to {APP_PICTURE_MB.most}</small></label>
      <input
        id="app-picture-mb"
        class="input"
        type="number"
        min={APP_PICTURE_MB.least}
        max={APP_PICTURE_MB.most}
        value={settings.appPictureMegabytes}
        onchange={(e) => {
          settings.appPictureMegabytes = within(e.currentTarget.valueAsNumber, APP_PICTURE_MB)
          e.currentTarget.value = String(settings.appPictureMegabytes)
        }}
      />
    </div>
  </div>

  <form
    class="row"
    onsubmit={(e) => {
      e.preventDefault()
      void add()
    }}
  >
    <input
      class="input"
      aria-label="New app's name"
      placeholder="A new app's name, such as Loom"
      maxlength="64"
      bind:value={newName}
      disabled={clientApps.busy}
    />
    <button class="sbtn" type="submit" disabled={clientApps.busy || !newName.trim()}>Add app</button>
  </form>
</div>

<style>
  .apps {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .app {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--surface-2);
  }
  .app__head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .app__name {
    flex: 1;
    font-weight: 700;
  }
  .app__meta {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .confirm {
    flex-wrap: wrap;
  }
  .key-shown {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--accent);
    border-radius: 12px;
    background: var(--accent-tint);
  }
  .key-shown p {
    margin: 0;
  }
  .key {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: 13px;
  }
  .key-row {
    align-items: center;
  }
  form.row .input {
    flex: 1;
  }
  .part {
    margin: 6px 0 0;
    font-size: 14px;
    font-weight: 700;
  }
  .limits > .field {
    flex: 1;
  }
</style>
