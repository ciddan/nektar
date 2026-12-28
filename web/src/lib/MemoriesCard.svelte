<script lang="ts">
  // Settings' "Memories": what the model keeps between chats. Those that wait for the user, the
  // list to search, add to and edit, when the model may save, the limits, and those removed. The
  // parts are in memories/.
  import { onMount } from 'svelte'
  import { chosen, modelName } from './engine.svelte'
  import { addMemory, forgetMemory, loadAfterSettings, loadMemories, memories, places, reason, restoreMemory } from './memories.svelte'
  import MemoryCard from './memories/MemoryCard.svelte'
  import MemoryEditor from './memories/MemoryEditor.svelte'
  import MemoryRow from './memories/MemoryRow.svelte'
  import RemovedMemories from './memories/RemovedMemories.svelte'
  import { ancestry } from './project-tree'
  import { projects } from './projects.svelte'
  import type { Memory } from './server-types'
  import {
    MEMORY_DETAILS_CHARS,
    MEMORY_LINE_CHARS,
    MEMORY_READS,
    MEMORY_SAVES,
    MEMORY_TOKENS,
    settings,
    within,
    type MemoryApproval,
    type Settings,
  } from './settings.svelte'
  import { fmt, nf } from './util'

  type Limit =
    | 'memoryTokens'
    | 'memoryLineChars'
    | 'memoryDetailsChars'
    | 'memorySaves'
    | 'memoryReads'
  type Bounds = { default: number; least: number; most: number }

  const APPROVALS: { value: MemoryApproval; label: string }[] = [
    { value: 'outside', label: 'After something from outside' },
    { value: 'always', label: 'Always' },
    { value: 'never', label: 'Never' },
  ]

  let query = $state('')
  /** the list: every memory, or those a chat in no project or in one is given */
  let where = $state<'all' | 'loose' | { project: string }>('all')
  let adding = $state(false)
  /** the one just removed, to bring back */
  let removed = $state<Memory | null>(null)
  let problem = $state<string | null>(null)

  onMount(() => void loadMemories())

  const whereValue = $derived(typeof where === 'string' ? where : 'in:' + where.project)
  function choose(value: string) {
    where = value.startsWith('in:') ? { project: value.slice(3) } : value === 'loose' ? 'loose' : 'all'
  }

  /** the project whose chats the list is of, if it is of one's */
  const project = $derived(typeof where === 'string' ? null : where.project)
  const shown = $derived.by(() => {
    const above = new Set(ancestry(projects.list, project).map((p) => p.id))
    const words = query.toLowerCase().split(/\s+/).filter(Boolean)
    return memories.list.filter((m) => {
      const here = where === 'all' || !m.project_id || above.has(m.project_id)
      const text = `${m.line}\n${m.details}`.toLowerCase()
      return here && words.every((word) => text.includes(word))
    })
  })

  /** those a chat isn't given at its start: where the list is of, or for all, where each applies */
  const leftOut = (m: Memory) =>
    memories.leftOut[(where === 'all' ? m.project_id : project) ?? '']?.includes(m.id) ?? false

  /** the share of the chosen model's context the budget is */
  const share = $derived.by(() => {
    const size = chosen()?.context_length
    if (!size || !settings.model) return ''
    const percent = (100 * settings.memoryTokens) / size
    return `, ${percent < 0.1 ? 'under 0.1' : fmt(percent)}% of ${modelName(settings.model)}'s context`
  })

  async function run(work: () => Promise<unknown>) {
    problem = null
    try {
      await work()
      return true
    } catch (error) {
      problem = reason(error)
      return false
    }
  }

  async function remove(memory: Memory) {
    if (await run(() => forgetMemory(memory.id))) removed = memory
  }

  async function bringBack() {
    const memory = removed
    removed = null
    if (memory) await run(() => restoreMemory(memory.id))
  }

  function set(key: Limit, bounds: Bounds, input: HTMLInputElement) {
    ;(settings as Pick<Settings, Limit>)[key] = within(input.valueAsNumber, bounds)
    input.value = String(settings[key])
    if (key === 'memoryTokens') void loadAfterSettings()
  }
</script>

<div class="card form" id="memories">
  <h2 class="h2">Memories</h2>
  <p class="sub" style="margin:0">
    What the model keeps between chats: it saves what it finds worth knowing later, and every chat starts with the
    lines that apply in it. A change here reaches each chat with its next message.
  </p>
  <div class="field">
    <span>Memories <small>off: no chat is given them, and none are saved</small></span>
    <div class="seg" role="group" aria-label="Memories">
      <button aria-pressed={!settings.memories} onclick={() => (settings.memories = false)}>Off</button>
      <button aria-pressed={settings.memories} onclick={() => (settings.memories = true)}>On</button>
    </div>
  </div>
  {#if memories.error}<p class="serve-problem" role="alert">{memories.error}</p>{/if}

  {#if memories.waiting.length}
    <section class="part" aria-label="Waiting for you">
      <h3>Waiting for you</h3>
      {#each memories.waiting as change (change.id)}<MemoryCard {change} />{/each}
    </section>
  {/if}

  <section class="part" aria-label="All memories">
    <div class="row tools">
      <input class="input" type="search" aria-label="Search the memories" placeholder="Search" bind:value={query} />
      {#if projects.list.length}
        <select
          class="select"
          aria-label="Memories shown"
          value={whereValue}
          onchange={(e) => choose(e.currentTarget.value)}
        >
          <option value="all">All memories</option>
          <option value="loose">In a chat in no project</option>
          {#each places() as place (place.id)}<option value="in:{place.id}">In {place.name}</option>{/each}
        </select>
      {/if}
      <button class="sbtn" disabled={adding} onclick={() => (adding = true)}>Add memory</button>
    </div>
    {#if adding}
      <div class="adding">
        <MemoryEditor
          memory={{ line: '', details: '', project_id: project }}
          save="Add"
          onsave={addMemory}
          onclose={() => (adding = false)}
        />
      </div>
    {/if}
    {#if problem}<p class="serve-problem" role="alert">{problem}</p>{/if}
    {#if removed}
      <div class="row undo" role="status">
        <span>Removed “{removed.line}”</span>
        <button class="sbtn" onclick={bringBack}>Undo</button>
      </div>
    {/if}
    {#if shown.length}
      <ul class="list" aria-label="Memories">
        {#each shown as memory (memory.id)}
          <MemoryRow {memory} leftOut={leftOut(memory)} onremove={() => remove(memory)} />
        {/each}
      </ul>
    {:else if memories.loaded}
      <p class="sub" style="margin:0">
        {memories.list.length ? 'None of the memories match.' : 'No memories yet.'}
      </p>
    {/if}
  </section>

  <div class="field">
    <label for="memory-approval"
      >Ask me before saving <small>outside: web pages, searches, repositories, packages and downloads</small></label
    >
    <select id="memory-approval" class="select" bind:value={settings.memoryApproval}>
      {#each APPROVALS as { value, label } (value)}<option {value}>{label}</option>{/each}
    </select>
  </div>
  <div class="field">
    <span>Give them to remote models <small>the memories are sent to the remote API</small></span>
    <div class="seg" role="group" aria-label="Give them to remote models">
      <button aria-pressed={!settings.memoriesRemote} onclick={() => (settings.memoriesRemote = false)}>Off</button>
      <button aria-pressed={settings.memoriesRemote} onclick={() => (settings.memoriesRemote = true)}>On</button>
    </div>
  </div>
  <div class="grid2">
    {@render limit('memory-tokens', "Tokens at a chat's start", 'memoryTokens', MEMORY_TOKENS, share)}
    {@render limit('memory-line-chars', "A memory's line", 'memoryLineChars', MEMORY_LINE_CHARS, ' characters')}
    {@render limit('memory-details-chars', "A memory's details", 'memoryDetailsChars', MEMORY_DETAILS_CHARS, ' characters')}
    {@render limit('memory-saves', 'Saved in one answer', 'memorySaves', MEMORY_SAVES)}
    {@render limit('memory-reads', 'Reads in one answer', 'memoryReads', MEMORY_READS)}
  </div>
  <RemovedMemories />
</div>

{#snippet limit(id: string, label: string, key: Limit, bounds: Bounds, more = '')}
  <div class="field">
    <label for={id}>{label} <small>{nf(bounds.least)} to {nf(bounds.most)}{more}</small></label>
    <input
      {id}
      class="input"
      type="number"
      min={bounds.least}
      max={bounds.most}
      value={settings[key]}
      onchange={(e) => set(key, bounds, e.currentTarget)}
    />
  </div>
{/snippet}

<style>
  .part {
    display: grid;
    gap: 10px;
  }
  .part h3 {
    margin: 0;
    font-size: 14px;
    font-weight: 700;
  }
  .tools {
    flex-wrap: wrap;
  }
  .tools .input {
    flex: 1 1 140px;
    width: auto;
  }
  .tools .select {
    flex: 1 1 140px;
    width: auto;
    min-width: 0;
  }
  .adding {
    padding: 12px;
    border: 1px solid var(--accent);
    border-radius: 12px;
  }
  .undo {
    justify-content: space-between;
    padding: 6px 6px 6px 12px;
    border-radius: 10px;
    background: var(--surface-2);
    font-size: 13px;
  }
  .undo span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .list {
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: 12px;
  }
  .list > :global(li + li) {
    border-top: 1px solid var(--line-soft);
  }
</style>
