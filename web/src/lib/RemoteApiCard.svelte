<script lang="ts">
  // Settings' "Remote API": an OpenAI-compatible API elsewhere, whose models are offered beside
  // the local ones. Its key goes to the server and is never shown again.
  import { remoteApi, saveRemote } from './remote-api.svelte'
  import { textOrNull } from './util'

  const remote = $derived(remoteApi.status)
  const state = $derived.by(() => {
    if (remoteApi.busy) return 'Checking…'
    if (!remote?.name) return 'Not set up'
    if (remote.error) return `${remote.name} doesn't answer`
    const count = remote.models?.length ?? 0
    return `${remote.name} answers · ${count} ${count === 1 ? 'model' : 'models'}`
  })
  /** nothing can be changed while a save is under way, or without a config file to save in */
  const locked = $derived(remoteApi.busy || !remote?.can_save)

  /** saves a new key and empties the field, which never shows the saved one */
  function saveKey(field: HTMLInputElement) {
    const key = field.value.trim()
    field.value = ''
    if (key) void saveRemote({}, key)
  }
</script>

{#if remote}
  <div class="card form" id="remote-api">
    <h2 class="h2">Remote API</h2>
    <p class="sub" style="margin:0">
      An OpenAI-compatible API elsewhere, such as OpenAI, OpenRouter, or a vLLM, Ollama or LM Studio server on another
      machine. Its models are listed beside these, and its key stays in Nektar's server.
    </p>
    <div class="row">
      <span class="status" data-ok={String(!!remote.name && !remote.error)}><i></i>{state}</span>
    </div>
    {#if remoteApi.error}<p class="serve-problem">{remoteApi.error}</p>{/if}
    {#if remote.error}<p class="serve-problem">{remote.error}</p>{/if}
    {#if !remote.can_save}
      <p class="sub" style="margin:0">Nektar has no config file, so these settings can't be saved.</p>
    {/if}

    <div class="field">
      <label for="remote-url">Address <small>as its documentation gives it, with the /v1</small></label>
      <input
        id="remote-url"
        class="input"
        spellcheck="false"
        placeholder="https://api.openai.com/v1"
        value={remote.url_from_env ?? remote.settings.url ?? ''}
        disabled={!!remote.url_from_env || locked}
        onchange={(e) => saveRemote({ url: textOrNull(e.currentTarget.value) })}
      />
      {#if remote.url_from_env}
        <small class="sub">NEKTAR_REMOTE_URL or --remote-url sets it, in place of the saved one</small>
      {/if}
    </div>
    <div class="field">
      <label for="remote-key">API key <small>kept in a file only you can read, and never shown again</small></label>
      <div class="row key-row">
        <input
          id="remote-key"
          class="input"
          type="password"
          autocomplete="off"
          spellcheck="false"
          placeholder={remote.has_key ? 'Saved. Type a new one to replace it' : 'None, for a server that needs none'}
          disabled={locked}
          onchange={(e) => saveKey(e.currentTarget)}
        />
        {#if remote.has_key}
          <button class="sbtn" disabled={remoteApi.busy} onclick={() => saveRemote({}, null)}>Forget key</button>
        {/if}
      </div>
      {#if remote.key_from_env}
        <small class="sub">NEKTAR_REMOTE_KEY sets it, in place of the saved one</small>
      {/if}
    </div>
    <div class="field">
      <label for="remote-models">Models <small>the ones to offer, separated by commas; empty: all it lists</small></label>
      <input
        id="remote-models"
        class="input"
        spellcheck="false"
        placeholder="all it lists"
        value={remote.settings.models.join(', ')}
        disabled={locked}
        onchange={(e) =>
          saveRemote({
            models: e.currentTarget.value
              .split(',')
              .map((m) => m.trim())
              .filter(Boolean),
          })}
      />
    </div>
    <div class="grid2">
      <div class="field">
        <label for="remote-name">Name <small>its models' heading</small></label>
        <input
          id="remote-name"
          class="input"
          placeholder={remote.name ?? 'its host'}
          value={remote.settings.name ?? ''}
          disabled={locked}
          onchange={(e) => saveRemote({ name: textOrNull(e.currentTarget.value) })}
        />
      </div>
      <div class="field">
        <label for="remote-context">Context <small>tokens, for a model its list doesn't say</small></label>
        <input
          id="remote-context"
          class="input"
          type="number"
          min="1024"
          step="1024"
          placeholder="32768"
          value={remote.settings.context ?? ''}
          disabled={locked}
          onchange={(e) => {
            const n = parseInt(e.currentTarget.value, 10)
            void saveRemote({ context: n > 0 ? n : null })
          }}
        />
      </div>
    </div>
    <div class="field">
      <span>Reads pictures <small>for a model its list doesn't say</small></span>
      <div class="seg">
        <button
          aria-pressed={!remote.settings.pictures}
          disabled={locked}
          onclick={() => saveRemote({ pictures: false })}>No</button
        >
        <button
          aria-pressed={remote.settings.pictures}
          disabled={locked}
          onclick={() => saveRemote({ pictures: true })}>Yes</button
        >
      </div>
    </div>
  </div>
{/if}

<style>
  .key-row {
    flex-wrap: nowrap;
  }
  .key-row .input {
    flex: 1;
    min-width: 0;
  }
</style>
