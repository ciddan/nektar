<script lang="ts">
  // Settings' "ComfyUI": where it answers, how it previews, and how it and llama.cpp share the
  // GPU. These are saved with llama.cpp's settings, so the card is there whenever the server has
  // them. The limits on making pictures are the page's own settings, kept with
  // the others.
  import { hasLlamaCard, llamaServe, saveLlamaServe } from './llama-serve.svelte'
  import LimitField from './LimitField.svelte'
  import { within } from './limits'
  import { textOrNull } from './util'

  /** How many latest requests the kept prompt cache is chosen from: the server's default and bounds. */
  const KEEP_FROM = { default: 16, least: 1, most: 64 }
  /** ComfyUI's preview methods, as the server takes them (COMFYUI_PREVIEWS in serve_settings.rs). */
  const PREVIEWS = [
    ['taesd', 'Tiny VAE'],
    ['latent2rgb', 'Rough'],
    ['none', 'None'],
    ['comfyui', 'As ComfyUI starts'],
  ] as const

  const router = $derived(llamaServe.status)
  const handOver = $derived(router?.settings.hand_over ?? false)

  /** Saves the address; without one there is nothing to hand the GPU over to. */
  function saveAddress(value: string) {
    const comfyui = textOrNull(value)
    void saveLlamaServe({ comfyui, hand_over: comfyui !== null && handOver })
  }
</script>

{#if router}
  <div class="card form" id="comfyui">
    <h2 class="h2">ComfyUI</h2>
    <!-- llama.cpp's card says what went wrong with a save, when it's shown -->
    {#if llamaServe.error && !hasLlamaCard()}<p class="serve-problem">{llamaServe.error}</p>{/if}
    <div class="field">
      <label for="comfyui-url">Address <small>where it answers; Nektar's skills make pictures with it</small></label>
      <input
        id="comfyui-url"
        class="input"
        spellcheck="false"
        placeholder="http://127.0.0.1:8188"
        value={router.settings.comfyui ?? ''}
        onchange={(e) => saveAddress(e.currentTarget.value)}
      />
    </div>
    <div class="field">
      <span>Previews</span>
      <div class="seg">
        {#each PREVIEWS as [method, label] (method)}
          <button
            aria-pressed={router.settings.comfyui_previews === method}
            disabled={llamaServe.busy}
            onclick={() => saveLlamaServe({ comfyui_previews: method })}>{label}</button
          >
        {/each}
      </div>
      <small class="sub"
        >How ComfyUI shows a picture as it's made, in a workflow without KJNodes' Model Preview Override, which sends
        its own. The tiny VAE's are sharp where ComfyUI has one for the model in models/vae_approx, and rough where it
        hasn't; "As ComfyUI starts" leaves it to its --preview-method, which shows none unless it's set.</small
      >
    </div>
    <LimitField
      id="image-runs"
      limit="imageRuns"
      label="Workflow runs in one answer"
      hint={({ most }) => `up to ${most}`}
    >
      <small class="sub"
        >How many times the model may run a workflow before it has to answer. Each picture is a run of its own, so a
        batch to upscale needs as many as it has pictures.</small
      >
    </LimitField>
    <LimitField
      id="lora-rounds"
      limit="loraRounds"
      label="Rounds to search LoRAs in"
      hint={({ most }) => `an answer, up to ${most}`}
    >
      <small class="sub"
        >How many more rounds of calls an answer that makes pictures has, for the LoRAs its workflow may take.</small
      >
    </LimitField>
    <LimitField
      id="node-rounds"
      limit="nodeRounds"
      label="Rounds to look up nodes in"
      hint={({ most }) => `an answer, up to ${most}`}
    >
      <small class="sub"
        >How many more rounds of calls an answer has while its model may look up ComfyUI's nodes, as it does to write a
        workflow.</small
      >
    </LimitField>
    <LimitField
      id="image-minutes"
      limit="imageMinutes"
      label="Time a workflow run may take"
      hint={({ most }) => `minutes, up to ${most}`}
    >
      <small class="sub"
        >A run that takes longer is stopped, its wait in ComfyUI's queue included: a slow workflow, or a batch queued
        together, needs more. It holds for other apps' runs too.</small
      >
    </LimitField>
    <LimitField
      id="images-at-once"
      limit="imagesAtOnce"
      label="Runs in the background at once"
      hint={({ most }) => `a chat, up to ${most}`}
    >
      <small class="sub">Side by side, the chat goes on while this many runs wait or work.</small>
    </LimitField>
    <div class="field">
      <span>Sharing the GPU</span>
      <div class="seg">
        <button aria-pressed={!handOver} disabled={llamaServe.busy} onclick={() => saveLlamaServe({ hand_over: false })}
          >Side by side</button
        >
        <button
          aria-pressed={handOver}
          disabled={llamaServe.busy || !router.settings.comfyui}
          onclick={() => saveLlamaServe({ hand_over: true })}>Hand over</button
        >
      </div>
      <small class="sub"
        >{handOver
          ? "One at a time: a ComfyUI workflow waits for the reply being written, then the model leaves the card; a chat waits for ComfyUI's work, then ComfyUI's models leave. ComfyUI needs Nektar's nektar_gpu extension."
          : 'Both keep their models on the card, which has to hold them together.'}</small
      >
    </div>
    <div class="field">
      <span>Keep the prompt cache</span>
      <div class="seg">
        <button
          aria-pressed={router.settings.keep_cache}
          disabled={llamaServe.busy || !handOver}
          onclick={() => saveLlamaServe({ keep_cache: true })}>On</button
        >
        <button
          aria-pressed={!router.settings.keep_cache}
          disabled={llamaServe.busy || !handOver}
          onclick={() => saveLlamaServe({ keep_cache: false })}>Off</button
        >
      </div>
      <small class="sub"
        >{handOver
          ? "While ComfyUI works, the chat's prompt cache waits on disk in Nektar's data folder, so a long chat goes on without reading its prompt again. It can take a few GB until the model loads again. Only for a llama-server Nektar runs."
          : 'For handing the GPU over: side by side, the model keeps its cache on the card.'}</small
      >
    </div>
    {#if handOver && router.settings.keep_cache}
      <div class="field">
        <label for="keep-cache-from">Kept from the latest <small>chat requests</small></label>
        <input
          id="keep-cache-from"
          class="input"
          type="number"
          min={KEEP_FROM.least}
          max={KEEP_FROM.most}
          value={router.settings.keep_cache_from}
          disabled={llamaServe.busy}
          onchange={(e) => {
            const n = within(e.currentTarget.valueAsNumber, KEEP_FROM)
            e.currentTarget.value = String(n)
            void saveLlamaServe({ keep_cache_from: n })
          }}
        />
        <small class="sub"
          >The chat's follow-up requests push its prompt out of llama-server's slots, so before keeping
          it Nektar asks the chat's newest of these again, for one token. More reaches past a burst of
          short requests.</small
        >
      </div>
    {/if}
  </div>
{/if}
