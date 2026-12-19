<script lang="ts">
  // Settings' "Speech": Kokoro, which reads text aloud on the CPU. Whether Nektar runs it, the
  // voice it speaks in, a sample, and how far ahead of the listener it works. The command is the
  // config file's to set.
  import {
    DEFAULT_VOICE,
    kokoroAnswers,
    kokoroServe,
    kokoroText,
    restartKokoroServe,
    saveKokoroServe,
    trySample,
  } from './kokoro-serve.svelte'
  import { textOrNull } from './util'

  const kokoro = $derived(kokoroServe.status)
  /** Nektar started the one that runs, so it can start it again */
  const owned = $derived(kokoro?.state === 'running' || kokoro?.state === 'starting')
  const standing = $derived(kokoroText())
  const note = $derived.by(() => {
    if (!kokoro) return ''
    if (!kokoro.available && kokoro.url) return `Nektar uses the Kokoro at ${kokoro.url} as it is.`
    if (!kokoro.available) return kokoro.reason ?? ''
    if (kokoro.state === 'external')
      return 'Something else answers on the port Nektar chose for Kokoro. Restart Nektar to pick another.'
    if (owned)
      return kokoro.applied
        ? `It answers at ${kokoro.url}. Nektar stops it when it quits.`
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })
  let sampling = $state(false)
  let sampleError = $state('')

  async function sample() {
    if (!kokoro) return
    sampling = true
    sampleError = ''
    try {
      await trySample(kokoro.settings.voice ?? DEFAULT_VOICE, kokoro.settings.speed)
    } catch (e) {
      sampleError = e instanceof Error ? e.message : String(e)
    } finally {
      sampling = false
    }
  }

  function number(value: string, fallback: number): number {
    const n = parseInt(value, 10)
    return Number.isFinite(n) ? n : fallback
  }

  function decimal(value: string, fallback: number): number {
    const n = parseFloat(value)
    return Number.isFinite(n) ? n : fallback
  }
</script>

{#if kokoro}
  <div class="card form" id="kokoro-serve">
    <h2 class="h2">Speech</h2>
    <div class="row">
      <span class="status" data-ok={String(kokoroAnswers())}><i></i>{standing}</span>
      {#if kokoro.available && kokoro.settings.command}
        <button
          class="sbtn"
          onclick={restartKokoroServe}
          disabled={kokoroServe.busy || kokoro.state === 'starting'}
          >{owned ? 'Restart Kokoro' : 'Start Kokoro'}</button
        >
      {/if}
    </div>
    {#if note}<p class="sub" style="margin:0">{note}</p>{/if}
    {#if kokoro.state === 'failed' && kokoro.error}
      <pre class="serve-error">{kokoro.error}</pre>
    {/if}
    {#if kokoro.available && kokoro.settings.command}
      <p class="sub" style="margin:0">Its log is in {kokoro.log}</p>
    {/if}
    {#if kokoroServe.error}<p class="serve-problem">{kokoroServe.error}</p>{/if}
    {#if kokoro.settings_error}
      <p class="serve-problem">{kokoro.settings_error}. Nektar uses the defaults until it's fixed.</p>
    {/if}

    {#if kokoro.available}
      <div class="field">
        <span>Start with Nektar</span>
        <div class="seg">
          <button
            aria-pressed={kokoro.settings.start}
            disabled={kokoroServe.busy}
            onclick={() => saveKokoroServe({ start: true })}>On</button
          >
          <button
            aria-pressed={!kokoro.settings.start}
            disabled={kokoroServe.busy}
            onclick={() => saveKokoroServe({ start: false })}>Off</button
          >
        </div>
      </div>
      <div class="field">
        <label for="kokoro-command">Command <small>Kokoro-FastAPI or Kokoros, with {'{port}'} where its port goes</small></label>
        <input
          id="kokoro-command"
          class="input"
          spellcheck="false"
          readonly
          aria-describedby="kokoro-command-where"
          placeholder="none yet"
          value={kokoro.settings.command ?? ''}
        />
        {#if kokoro.command_error}
          <small class="serve-problem">{kokoro.command_error}</small>
        {:else if kokoro.command}
          <small class="sub">Runs {kokoro.command}</small>
        {/if}
        <small class="sub" id="kokoro-command-where">
          Set in Nektar's config file{#if kokoro.config_file}, <code>{kokoro.config_file}</code>{/if}, as
          <code>command</code> under <code>[kokoro_server]</code>: Settings can't choose a program to run.
        </small>
      </div>
    {/if}

    <div class="field">
      <label for="kokoro-voice">Voice <small>when a request names none; a blend such as af_bella(2)+af_sky(1) works too</small></label>
      <div class="row">
        <input
          id="kokoro-voice"
          class="input"
          spellcheck="false"
          list="kokoro-voices"
          placeholder={DEFAULT_VOICE}
          value={kokoro.settings.voice ?? ''}
          onchange={(e) => saveKokoroServe({ voice: textOrNull(e.currentTarget.value) })}
        />
        <button class="sbtn" onclick={sample} disabled={sampling || !kokoroAnswers()}
          >{sampling ? 'Speaking…' : 'Play a sample'}</button
        >
      </div>
      <datalist id="kokoro-voices">
        {#each kokoroServe.voices as voice (voice)}<option value={voice}></option>{/each}
      </datalist>
      {#if sampleError}<small class="serve-problem">{sampleError}</small>{/if}
    </div>
    <div class="grid2">
      <div class="field">
        <label for="kokoro-speed">Speed <small>when a request gives none; 1 is Kokoro's own pace</small></label>
        <input
          id="kokoro-speed"
          class="input"
          type="number"
          min="0.25"
          max="4"
          step="0.05"
          value={kokoro.settings.speed}
          onchange={(e) =>
            saveKokoroServe({ speed: decimal(e.currentTarget.value, kokoro.settings.speed) })}
        />
      </div>
      {#if kokoro.available}
        <div class="field">
          <label for="kokoro-threads">CPU threads <small>Kokoro may use</small></label>
          <input
            id="kokoro-threads"
            class="input"
            type="number"
            min="1"
            max="64"
            value={kokoro.settings.threads}
            onchange={(e) =>
              saveKokoroServe({ threads: number(e.currentTarget.value, kokoro.settings.threads) })}
          />
        </div>
      {/if}
      <div class="field">
        <label for="kokoro-ahead">Made ahead <small>seconds of audio, at most, before the listener</small></label>
        <input
          id="kokoro-ahead"
          class="input"
          type="number"
          min="2"
          max="600"
          value={kokoro.settings.ahead_seconds}
          onchange={(e) =>
            saveKokoroServe({
              ahead_seconds: number(e.currentTarget.value, kokoro.settings.ahead_seconds),
            })}
        />
      </div>
      <div class="field">
        <label for="kokoro-max">Longest text <small>characters a request may send</small></label>
        <input
          id="kokoro-max"
          class="input"
          type="number"
          min="100"
          max="1000000"
          step="1000"
          value={kokoro.settings.max_chars}
          onchange={(e) =>
            saveKokoroServe({ max_chars: number(e.currentTarget.value, kokoro.settings.max_chars) })}
        />
      </div>
    </div>
  </div>
{/if}
