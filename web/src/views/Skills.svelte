<script lang="ts">
  import { tick } from 'svelte'
  import AliasField from '../lib/AliasField.svelte'
  import { exportSkill } from '../lib/export'
  import Icon from '../lib/Icon.svelte'
  import SkillFiles from '../lib/SkillFiles.svelte'
  import Switch from '../lib/Switch.svelte'
  import {
    createSkill,
    deleteSkill,
    editSkill,
    setDocumentType,
    setManual,
    findSkill,
    importSkill,
    isBuiltin,
    skillName,
    skillOn,
    skillPreview,
    skills,
    turnSkill,
    type Skill,
  } from '../lib/skills.svelte'
  import { typeFrom } from '../lib/json-doc'
  import { forgetAlias } from '../lib/shortcuts.svelte'
  import { appsOfSkill, clientApps, loadApps, offerSkill } from '../lib/client-apps.svelte'
  import { nf } from '../lib/util'

  let selectedId = $state(skills.items[0]?.id)
  let query = $state('')
  let pending = $state<Skill | null>(null)
  let nameInput = $state<HTMLInputElement>()
  /** why the last import or export failed, shown under the list */
  let problem = $state<string | null>(null)
  let importPicker = $state<HTMLInputElement>()
  let importing = $state(false)
  let deleteDialog: HTMLDialogElement

  const selected = $derived(findSkill(selectedId))
  const filtered = $derived.by(() => {
    const needle = query.trim().toLowerCase()
    return skills.items.filter((s) =>
      [skillName(s), s.description, s.text].some((t) => t.toLowerCase().includes(needle)),
    )
  })
  /** estimated at four characters per token, as the prompts are */
  const tokensOf = (text: string) => Math.ceil(text.trim().length / 4)
  /** what every request carries: each skill's name and description, of those turned on */
  const listTokens = $derived(
    skills.items
      .filter(skillOn)
      .reduce((sum, s) => sum + tokensOf(s.name + s.description) + 8, 0),
  )

  async function add(copy?: Skill) {
    selectedId = createSkill(copy)
    query = ''
    await tick()
    nameInput?.focus()
    nameInput?.select()
  }

  const reason = (error: unknown) => (error instanceof Error ? error.message : '')

  // the apps a skill may be offered to (Settings, Apps)
  $effect(() => {
    void loadApps()
  })

  /** why the type of document typed for the skill isn't taken, while it isn't */
  let typeProblem = $state<string | null>(null)
  $effect(() => {
    void selectedId
    typeProblem = null
  })

  async function saveAsFile(s: Skill) {
    problem = null
    try {
      await exportSkill(s.id)
    } catch (error) {
      problem = `Couldn’t export ${skillName(s)}. ${reason(error)}`.trim()
    }
  }

  async function picked(e: Event & { currentTarget: HTMLInputElement }) {
    const zip = e.currentTarget.files?.[0]
    e.currentTarget.value = ''
    if (!zip) return
    problem = null
    importing = true
    try {
      selectedId = await importSkill(zip)
      query = ''
    } catch (error) {
      problem = `Couldn’t import ${zip.name}. ${reason(error)}`.trim()
    }
    importing = false
  }

  function askDelete(s: Skill) {
    pending = s
    deleteDialog.showModal()
  }

  function remove() {
    if (!pending) return
    deleteSkill(pending.id)
    forgetAlias(pending.id)
    if (selectedId === pending.id) selectedId = skills.items[0]?.id
    deleteDialog.close()
  }
</script>

<div class="page__body library-page">
  <div class="wrap">
    {#if skills.items.length}
      <div class="library">
        <section class="card library-list" aria-label="Skills">
          <div class="library-list__tools">
            <label class="navsearch">
              <Icon name="search" size="sm" />
              <input type="search" aria-label="Search skills" placeholder="Search skills" bind:value={query} />
            </label>
            <button class="sbtn sbtn--primary" onclick={() => add()}><Icon name="plus" size="sm" />New skill</button>
            {@render importButton(true)}
          </div>
          {#each filtered as s (s.id)}
            {@const name = skillName(s)}
            <div class="library-row" class:current={s.id === selectedId}>
              <button class="menu__item" aria-pressed={s.id === selectedId} onclick={() => (selectedId = s.id)}>
                <span class="menu__icon"><Icon name="spark2" size="sm" /></span>
                <span class="menu__text">
                  <b title={name}>{name}</b>
                  <small title={skillPreview(s)}>{skillPreview(s)}</small>
                </span>
                {#if isBuiltin(s)}
                  <span class="badge badge--plain library-row__badge">{skillOn(s) ? 'Built-in' : 'Off'}</span>
                {/if}
              </button>
              <button class="btn-icon" aria-label={'Duplicate ' + name} title="Duplicate" onclick={() => add(s)}>
                <Icon name="copy" size="sm" />
              </button>
              <button
                class="btn-icon"
                aria-label={'Export ' + name}
                title="Export: save it with its files as a zip file"
                onclick={() => saveAsFile(s)}
              >
                <Icon name="download" size="sm" />
              </button>
              {#if !isBuiltin(s)}
                <button class="btn-icon library-row__delete" aria-label={'Delete ' + name} title="Delete" onclick={() => askDelete(s)}>
                  <Icon name="x" size="sm" />
                </button>
              {/if}
            </div>
          {:else}
            <p class="sub library-list__empty">No matching skills.</p>
          {/each}
          {#if problem}
            <p class="notice library-list__problem" role="alert">{problem}</p>
          {/if}
          <p class="sub library-list__note" title="Estimated at four characters per token">
            Every request carries the names and descriptions, ~{nf(listTokens)} tokens.
          </p>
        </section>

        {#if selected}
          {@const s = selected}
          {@const builtin = isBuiltin(s)}
          <section class="card form library-editor" aria-label="Skill editor">
            {#if builtin}
              <div class="library-editor__builtin">
                <p class="sub">
                  This skill comes with Nektar and is updated with it, so it can't be changed here. Duplicate it for a
                  copy of your own.
                </p>
                <Switch on={skillOn(s)} label="Use this skill" onchange={(on) => turnSkill(s, on)} />
              </div>
            {/if}
            <label class="field">
              <span>Name</span>
              <input class="input" placeholder="Untitled skill" value={s.name} readonly={builtin} bind:this={nameInput} oninput={(e) => editSkill(s, 'name', e.currentTarget.value)} />
            </label>
            <label class="field">
              <span>When to use it <small>the model reads this for every request, to choose a skill</small></span>
              <textarea class="area area--short" rows="3" placeholder="When the user wants a prompt for an image generator…" value={s.description} readonly={builtin} oninput={(e) => editSkill(s, 'description', e.currentTarget.value)}></textarea>
            </label>
            <label class="field">
              <span>Instructions <small>what the model reads once it uses the skill</small></span>
              <textarea class="area" rows="14" placeholder="How to do the task: steps, rules, a format, examples…" value={s.text} readonly={builtin} oninput={(e) => editSkill(s, 'text', e.currentTarget.value)}></textarea>
            </label>
            {#if !builtin}
              <div class="skill-documents">
                <label class="field">
                  <span>
                    Documents it describes
                    <small>a type, as character_bible: with the skill loaded, the model may propose such documents, for you to approve</small>
                  </span>
                  <input
                    class="input"
                    placeholder="None"
                    value={s.document_type ?? ''}
                    onchange={(e) => {
                      const type = typeFrom(e.currentTarget.value)
                      typeProblem = setDocumentType(s, type)
                      if (!typeProblem) e.currentTarget.value = type
                    }}
                  />
                </label>
                {#if typeProblem}<p class="problem" role="alert">{typeProblem}</p>{/if}
                <label class="check">
                  <input type="checkbox" checked={s.manual ?? false} onchange={(e) => setManual(s, e.currentTarget.checked)} />
                  <span>
                    Only when I choose it
                    <small>The model isn't offered it: you choose it for a message, beside the message box.</small>
                  </span>
                </label>
              </div>
            {/if}
            {#key s.id}
              <AliasField
                target={s.id}
                label="Shortcut"
                hint="type it after / in the message box to choose this skill"
              />
            {/key}
            {#if clientApps.list?.length}
              <fieldset class="offered">
                <legend>
                  Offered to apps
                  <small>they see and run its workflows; "Only when I choose it" keeps it from the chat's model</small>
                </legend>
                {#each clientApps.list as app (app.id)}
                  <label class="check">
                    <input
                      type="checkbox"
                      checked={appsOfSkill(s.id).some((a) => a.id === app.id)}
                      disabled={clientApps.busy}
                      onchange={(e) => offerSkill(s.id, app.id, e.currentTarget.checked)}
                    />
                    <span>{app.name}</span>
                  </label>
                {/each}
                {#if clientApps.error}<p class="problem" role="alert">{clientApps.error}</p>{/if}
              </fieldset>
            {/if}
            <SkillFiles skill={s} readonly={builtin} />
            {#if !s.name.trim() || !s.text.trim()}
              <p class="sub" style="margin:0">A skill needs a name and instructions before the model can use it.</p>
            {/if}
            <p class="sub library-editor__count" title="Estimated at four characters per token">
              ~{nf(tokensOf(s.text))} tokens when used
            </p>
          </section>
        {/if}
      </div>
    {:else}
      <section class="card library-empty">
        <span class="menu__icon"><Icon name="spark2" /></span>
        <h1 class="h2">Skills</h1>
        <p class="sub">
          A skill holds instructions for one kind of task, such as writing image prompts or technical documentation. The
          model sees each skill's name and when to use it, and loads the one that fits your message. You can also pick one
          for a message beside the message box.
        </p>
        <div class="row">
          <button class="sbtn sbtn--primary" onclick={() => add()}><Icon name="plus" size="sm" />New skill</button>
          {@render importButton(false)}
        </div>
        {#if problem}
          <p class="notice" role="alert">{problem}</p>
        {/if}
      </section>
    {/if}
  </div>
</div>

{#snippet importButton(compact: boolean)}
  <button
    class={compact ? 'btn-icon' : 'sbtn'}
    aria-label="Import a skill"
    title="Import a skill from a zip file a skill's export made"
    disabled={importing}
    onclick={() => importPicker?.click()}
  >
    <Icon name="upload" size="sm" />{#if !compact}Import{/if}
  </button>
{/snippet}

<input type="file" accept=".zip,application/zip" hidden aria-label="Skill to import" bind:this={importPicker} onchange={picked} />

<dialog class="card library-delete" aria-labelledby="skill-delete-title" bind:this={deleteDialog}>
  <h2 class="h2" id="skill-delete-title">Delete {pending ? skillName(pending) : 'skill'}?</h2>
  <p class="sub">Replies that used it keep what it said; the model can't choose it from now on.</p>
  <div class="row">
    <form method="dialog"><button class="sbtn">Cancel</button></form>
    <button class="sbtn library-row__delete" onclick={remove}>Delete skill</button>
  </div>
</dialog>


<style>
  /* the documents a skill describes, and whether only the user chooses it */
  .skill-documents {
    display: grid;
    gap: 8px;
  }
  .skill-documents .problem {
    margin: 0;
  }
  /* the apps a skill is offered to */
  .offered {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .offered legend {
    padding: 0;
    margin-bottom: 4px;
    font-weight: 600;
  }
  .offered legend small {
    display: block;
    font-weight: 400;
    color: var(--ink-muted);
  }
  .offered .problem {
    margin: 0;
  }
</style>
