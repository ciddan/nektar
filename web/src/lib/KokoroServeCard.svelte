<script lang="ts">
  // Settings' "Speech": Kokoro, which reads text aloud on the CPU. Whether Nektar runs it, the
  // voice it speaks in, a sample, and how far ahead of the listener it works. The command is the
  // config file's to set.
  import CommandField from './CommandField.svelte'
  import {
    DEFAULT_VOICE,
    kokoroAnswers,
    kokoroServe,
    kokoroText,
    restartKokoroServe,
    saveKokoroServe,
    trySample,
  } from './kokoro-serve.svelte'
  import NumberField from './NumberField.svelte'
  import { numberOr, wholeOr } from './numbers'
  import { owns } from './runners'
  import ServeCard from './ServeCard.svelte'
  import StartWithNektar from './StartWithNektar.svelte'
  import { textOrNull } from './util'

  const kokoro = $derived(kokoroServe.status)
  const standing = $derived(kokoroText())
  const note = $derived.by(() => {
    if (!kokoro) return ''
    if (!kokoro.available && kokoro.url) return `Nektar uses the Kokoro at ${kokoro.url} as it is.`
    if (!kokoro.available) return kokoro.reason ?? ''
    if (kokoro.state === 'external')
      return 'Something else answers on the port Nektar chose for Kokoro. Restart Nektar to pick another.'
    if (owns(kokoro.state))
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
</script>

{#if kokoro}
  {@const runs = kokoro.available && !!kokoro.settings.command}
  <ServeCard
    id="kokoro-serve"
    title="Speech"
    name="Kokoro"
    serve={kokoro}
    stands={standing}
    answers={kokoroAnswers()}
    startable={runs}
    busy={kokoroServe.busy}
    onstart={restartKokoroServe}
    {note}
    log={runs ? `Its log is in ${kokoro.log}` : undefined}
    problem={kokoroServe.error}
  >
    {#if kokoro.available}
      <StartWithNektar
        start={kokoro.settings.start}
        save={(start) => saveKokoroServe({ start })}
        disabled={kokoroServe.busy}
      />
      <CommandField
        id="kokoro-command"
        hint="Kokoro-FastAPI or Kokoros, with {'{port}'} where its port goes"
        placeholder="none yet"
        command={kokoro.settings.command ?? ''}
        found={kokoro}
        table="kokoro_server"
      />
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
      <NumberField
        id="kokoro-speed"
        label="Speed"
        hint="when a request gives none; 1 is Kokoro's own pace"
        value={kokoro.settings.speed}
        read={numberOr(kokoro.settings.speed)}
        save={(speed) => saveKokoroServe({ speed })}
        min={0.25}
        max={4}
        step={0.05}
      />
      {#if kokoro.available}
        <NumberField
          id="kokoro-threads"
          label="CPU threads"
          hint="Kokoro may use"
          value={kokoro.settings.threads}
          read={wholeOr(kokoro.settings.threads)}
          save={(threads) => saveKokoroServe({ threads })}
          min={1}
          max={64}
        />
      {/if}
      <NumberField
        id="kokoro-ahead"
        label="Made ahead"
        hint="seconds of audio, at most, before the listener"
        value={kokoro.settings.ahead_seconds}
        read={wholeOr(kokoro.settings.ahead_seconds)}
        save={(ahead_seconds) => saveKokoroServe({ ahead_seconds })}
        min={2}
        max={600}
      />
      <NumberField
        id="kokoro-max"
        label="Longest text"
        hint="characters a request may send"
        value={kokoro.settings.max_chars}
        read={wholeOr(kokoro.settings.max_chars)}
        save={(max_chars) => saveKokoroServe({ max_chars })}
        min={100}
        max={1000000}
        step={1000}
      />
    </div>
  </ServeCard>
{/if}
