<script lang="ts">
  // Settings' "RunPod": the account Nektar rents GPUs from to train LoRAs. Its key goes to the
  // server and is never shown again.
  import { loraPlaces } from './api'
  import LimitField from './LimitField.svelte'
  import LoraFolder from './LoraFolder.svelte'
  import { runpod, runpodReady, runpodText, saveRunPod } from './runpod.svelte'
  import { dollars, STOCK } from './runpod-rental'
  import RunPodLimits from './RunPodLimits.svelte'
  import RunPodRental from './RunPodRental.svelte'
  import Switch from './Switch.svelte'
  import { textOrNull } from './util'

  const status = $derived(runpod.status)
  const account = $derived(runpod.account)
  /** nothing can be changed while a save is under way, or without a config file to save in */
  const locked = $derived(runpod.busy || !status?.can_save)

  /** those ComfyUI has LoRAs in, to choose from; it may be off, and they are typed in then */
  let folders = $state<string[]>([])
  loraPlaces()
    .then((places) => (folders = places.folders))
    .catch(() => {})

  const chosen = $derived(status?.settings.gpus ?? [])
  const offered = $derived(account?.gpus ?? [])
  const others = $derived(offered.filter((gpu) => !chosen.includes(gpu.id)))

  /** a chosen GPU's name, and what is known of it */
  function gpuText(id: string): { name: string; detail: string } {
    const gpu = offered.find((g) => g.id === id)
    if (!gpu) return { name: id, detail: account?.gpus ? 'not offered by RunPod' : '' }
    return {
      name: gpu.name,
      detail: [`${gpu.memory_gb} GB`, `${dollars(gpu.price)} an hour`, STOCK[gpu.stock]]
        .filter(Boolean)
        .join(' · '),
    }
  }

  const first = (id: string) => saveRunPod({ gpus: [id, ...chosen.filter((g) => g !== id)] })
  const without = (id: string) => saveRunPod({ gpus: chosen.filter((g) => g !== id) })

  /** saves a new key and empties the field, which never shows the saved one */
  function saveKey(field: HTMLInputElement) {
    const key = field.value.trim()
    field.value = ''
    if (key) void saveRunPod({}, key)
  }

  /** saves a whole number, or puts the saved one back in the field */
  async function saveNumber(field: HTMLInputElement, name: 'disk_gb' | 'cap_usd' | 'idle_minutes' | 'at_once') {
    const n = Number(field.value)
    if (field.value.trim() && Number.isInteger(n) && n > 0) await saveRunPod({ [name]: n })
    field.value = String(runpod.status?.settings[name] ?? '')
  }
</script>

{#if status}
  {@const settings = status.settings}
  <div class="card form" id="runpod">
    <h2 class="h2">RunPod</h2>
    <p class="sub" style="margin:0">
      Rents a GPU by the hour to train LoRAs on, with Ostris' AI Toolkit. Always from the Secure Cloud. Its key stays in
      Nektar's server.
    </p>
    <div class="row">
      <span class="status" data-ok={String(runpodReady())}><i></i>{runpodText()}</span>
    </div>
    {#if runpod.error}<p class="serve-problem">{runpod.error}</p>{/if}
    {#if status.error}<p class="serve-problem">{status.error}</p>{/if}
    {#each account?.problems ?? [] as problem (problem)}<p class="serve-problem">{problem}</p>{/each}
    <RunPodRental />
    {#if !status.can_save}
      <p class="sub" style="margin:0">Nektar has no config file, so these settings can't be saved.</p>
    {/if}

    <div class="field">
      <label for="runpod-key">API key <small>kept in a file only you can read, and never shown again</small></label>
      <div class="row key-row">
        <input
          id="runpod-key"
          class="input"
          type="password"
          autocomplete="off"
          spellcheck="false"
          placeholder={status.has_key ? 'Saved. Type a new one to replace it' : 'None'}
          disabled={locked}
          onchange={(e) => saveKey(e.currentTarget)}
        />
        {#if status.has_key}
          <button class="sbtn" disabled={locked} onclick={() => saveRunPod({}, null)}>Forget key</button>
        {/if}
      </div>
    </div>
    <div class="field">
      <label for="runpod-template">Pod template <small>its id, from RunPod's My Templates</small></label>
      <input
        id="runpod-template"
        class="input"
        spellcheck="false"
        value={settings.template ?? ''}
        disabled={locked}
        onchange={(e) => saveRunPod({ template: textOrNull(e.currentTarget.value) })}
      />
      {#if account?.template}
        {@const template = account.template}
        <small class="sub">
          {template.name} · {template.image}{template.volume_gb ? ` · ${template.volume_gb} GB volume disk` : ''}
        </small>
      {/if}
    </div>

    <div class="field">
      <span>GPUs <small>the first one tried first</small></span>
      <ol class="gpus">
        {#each chosen as id, i (id)}
          {@const gpu = gpuText(id)}
          <li>
            <span class="gpus__name">{gpu.name}{#if gpu.detail}<small class="sub">{gpu.detail}</small>{/if}</span>
            {#if i > 0}
              <button class="sbtn" disabled={locked} aria-label="Try {gpu.name} first" onclick={() => first(id)}
                >First</button
              >
            {/if}
            {#if chosen.length > 1}
              <button class="sbtn" disabled={locked} aria-label="Remove {gpu.name}" onclick={() => without(id)}
                >Remove</button
              >
            {/if}
          </li>
        {/each}
      </ol>
      {#if others.length}
        <select
          class="select"
          aria-label="Add a GPU"
          disabled={locked}
          value=""
          onchange={(e) => {
            const id = e.currentTarget.value
            e.currentTarget.value = ''
            if (id) void saveRunPod({ gpus: [...chosen, id] })
          }}
        >
          <option value="">Add a GPU…</option>
          {#each others as gpu (gpu.id)}
            <option value={gpu.id}>{gpu.name} · {gpuText(gpu.id).detail}</option>
          {/each}
        </select>
      {/if}
    </div>

    <div class="field">
      <label for="runpod-cap">Most a pod may cost <small>dollars; Nektar asks before going past it</small></label>
      <input
        id="runpod-cap"
        class="input"
        type="number"
        min="1"
        value={settings.cap_usd}
        disabled={locked}
        onchange={(e) => saveNumber(e.currentTarget, 'cap_usd')}
      />
    </div>
    <div class="grid2">
      <div class="field">
        <label for="runpod-idle">Ends when idle <small>minutes</small></label>
        <input
          id="runpod-idle"
          class="input"
          type="number"
          min="1"
          value={settings.idle_minutes}
          disabled={locked}
          onchange={(e) => saveNumber(e.currentTarget, 'idle_minutes')}
        />
      </div>
      <div class="field">
        <label for="runpod-at-once">Trainings on a pod at once <small>the others wait here</small></label>
        <input
          id="runpod-at-once"
          class="input"
          type="number"
          min="1"
          value={settings.at_once}
          disabled={locked}
          onchange={(e) => saveNumber(e.currentTarget, 'at_once')}
        />
      </div>
      <div class="field">
        <label for="runpod-disk">Disk <small>GB, for the models</small></label>
        <input
          id="runpod-disk"
          class="input"
          type="number"
          min="50"
          value={settings.disk_gb}
          disabled={locked}
          onchange={(e) => saveNumber(e.currentTarget, 'disk_gb')}
        />
      </div>
    </div>
    <div class="field">
      <label for="runpod-lora-folder"
        >LoRA subfolder <small>among ComfyUI's LoRAs, where trained ones are saved unless you say otherwise</small
        ></label
      >
      <LoraFolder
        id="runpod-lora-folder"
        value={settings.lora_folder ?? ''}
        {folders}
        disabled={locked}
        onchange={(folder) => saveRunPod({ lora_folder: folder || null })}
      />
    </div>
    <RunPodLimits limits={settings.limits} {locked} />
    <label class="row">
      <Switch
        on={settings.in_chats}
        label={settings.in_chats ? 'Turn off training in chats' : 'Turn on training in chats'}
        disabled={locked}
        onchange={(on) => saveRunPod({ in_chats: on })}
      />
      <span>Let a chat's model ask to train LoRAs</span>
    </label>
    {#if settings.in_chats}
      <LimitField
        id="training-rounds"
        limit="trainingRounds"
        label="Rounds to ask for trainings in"
        hint={({ most }) => `how many more an answer that may train has, up to ${most}`}
      />
    {/if}
    <label class="row">
      <Switch
        on={settings.checkpoint_notes}
        label={settings.checkpoint_notes ? 'Turn off news of checkpoints' : 'Turn on news of checkpoints'}
        disabled={locked}
        onchange={(on) => saveRunPod({ checkpoint_notes: on })}
      />
      <span>Tell the chat at each checkpoint, with its samples; its model answers</span>
    </label>
    <p class="sub" style="margin:0">
      From sets it made or you attached, with running code on. Nothing is rented until you approve it in the chat.
    </p>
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
  .gpus {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .gpus li {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .gpus__name {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>
