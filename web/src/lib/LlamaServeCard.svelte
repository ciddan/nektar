<script lang="ts">
  // Settings' "llama.cpp": the llama-server Nektar runs, or one it uses as it is: whether it
  // runs, and what Nektar starts it with. The command is the config file's to set.
  import CommandField from './CommandField.svelte'
  import {
    hasLlamaCard,
    llamaServe,
    llamaText,
    restartLlamaServe,
    saveLlamaServe,
  } from './llama-serve.svelte'
  import NumberField from './NumberField.svelte'
  import { wholeOrNone } from './numbers'
  import { owns } from './runners'
  import ServeCard from './ServeCard.svelte'
  import StartWithNektar from './StartWithNektar.svelte'
  import { textOrNull } from './util'

  const router = $derived(llamaServe.status)
  const state = $derived(llamaText())
  const note = $derived.by(() => {
    if (!router) return ''
    if (!router.available) return `Nektar uses the llama-server at ${router.url} as it is.`
    if (router.state === 'external')
      return 'Something else answers on the port Nektar chose for llama-server. Restart Nektar to pick another.'
    if (owns(router.state))
      return router.applied
        ? `It answers at ${router.url}. Nektar stops it when it quits, and starts it again when models are added or removed.`
        : 'It runs with the settings it had. Restart it to apply the changes.'
    return ''
  })
</script>

{#if router && hasLlamaCard()}
  <ServeCard
    id="llama-serve"
    title="llama.cpp"
    name="llama-server"
    serve={router}
    stands={state}
    answers={router.state === 'running' || router.state === 'external'}
    startable={router.available}
    busy={llamaServe.busy}
    onstart={restartLlamaServe}
    {note}
    log={router.available
      ? `Its log, with what each model writes as it loads, is in ${router.log}`
      : undefined}
    problem={llamaServe.error}
  >
    {#if router.available}
      <StartWithNektar
        start={router.settings.start}
        save={(start) => saveLlamaServe({ start })}
        disabled={llamaServe.busy}
      />
      <CommandField
        id="llama-command"
        hint="a llama.cpp build of your own; Vulkan works well here"
        command={router.settings.command ?? 'llama-server'}
        found={router}
        table="llama_server"
      />
      <div class="field">
        <label for="llama-models-dir">Models folder <small>where Nektar keeps its llama.cpp models</small></label>
        <input
          id="llama-models-dir"
          class="input"
          spellcheck="false"
          placeholder={router.default_models_dir}
          value={router.settings.models_dir ?? ''}
          onchange={(e) => saveLlamaServe({ models_dir: textOrNull(e.currentTarget.value) })}
        />
      </div>
      <div class="grid2">
        <NumberField
          id="llama-idle"
          label="Free a model after"
          hint="minutes unused"
          value={router.settings.idle_minutes}
          read={wholeOrNone}
          save={(idle_minutes) => saveLlamaServe({ idle_minutes })}
          min={1}
          step={5}
          placeholder="never"
        />
        <div class="field">
          <label for="llama-extra">Extra arguments <small>for llama-server, as in a shell</small></label>
          <input
            id="llama-extra"
            class="input"
            spellcheck="false"
            placeholder="--flash-attn on"
            value={router.settings.extra_args}
            onchange={(e) => saveLlamaServe({ extra_args: e.currentTarget.value })}
          />
        </div>
      </div>
    {/if}
  </ServeCard>
{/if}
