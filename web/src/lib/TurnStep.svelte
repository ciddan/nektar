<script lang="ts">
  // One step of a reply: what the model did on the way to its answer, as a line that says how it
  // went (a run, a picture made, a page read, a file downloaded, pictures searched for).
  // WorkPanel.svelte lists them.
  import { chat } from './turn-state.svelte'
  import { documentsView } from './doc-store.svelte'
  import { go } from './router.svelte'
  import type { DownloadStep, Step, ViewStep, ProposalStep, TrainingStep } from './server-types'
  import type { Msg, StoredFile } from './conv-types'
  import { saveOriginal } from './export'
  import Icon from './Icon.svelte'
  import ImageStep from './ImageStep.svelte'
  import InstallStep from './InstallStep.svelte'
  import Lightbox from './Lightbox.svelte'
  import MapStep from './MapStep.svelte'
  import Markdown from './Markdown.svelte'
  import MemoryLine from './memories/MemoryLine.svelte'
  import RunStep from './RunStep.svelte'
  import { samplesText } from './runpod-rental'
  import { storedPreview } from './stored-image'
  import StepLine from './StepLine.svelte'
  import { noKind, stepVerb } from './turn-work'
  import { byteSize, host, nf, webUrl } from './util'

  let {
    step,
    at,
    reply,
    live,
  }: {
    step: Step
    /** its place among the reply's steps */
    at: number
    reply: Msg
    /** the reply is being written */
    live: boolean
  } = $props()

  /** a picture the model looked at, shown large: its hash */
  let viewed = $state<string | null>(null)
  let viewedAt = $state(0)

  /** The file a download step kept, to save, as the reply's files have it: none until it is
      kept, or once it's deleted. */
  function downloaded(download: DownloadStep): StoredFile | null {
    if (download.state !== 'ok' || !download.hash) return null
    const files = reply.files ?? []
    return (
      files.find((f) => f.hash === download.hash && f.name === download.name) ??
      files.find((f) => f.hash === download.hash) ??
      null
    )
  }

  /** How much a proposal changes: "3 keys, 1 file". */
  function proposalSize(proposal: ProposalStep) {
    const keys = proposal.changes.length + (proposal.more_changes ?? 0)
    const parts = [
      keys && `${nf(keys)} ${keys === 1 ? 'key' : 'keys'}`,
      proposal.files.length && `${nf(proposal.files.length)} ${proposal.files.length === 1 ? 'file' : 'files'}`,
    ].filter(Boolean)
    return parts.join(', ')
  }

  /** A path's last part, to name the file: /work/out/crop.png -> crop.png */
  const fileName = (path: string) => path.split('/').filter(Boolean).at(-1) ?? path

  /** A picture's width and height, as a step says them: 2000×100 */
  const pixels = ([width, height]: [number, number]) => `${width}×${height}`

  /** How large a picture is, and how large the model saw it when that was smaller. */
  function viewedSize({ size, shown }: ViewStep) {
    if (!size) return ''
    return shown ? `${pixels(size)}, seen at ${pixels(shown)}` : pixels(size)
  }

  /** Where a training's step left it: what it saved, which samples it got, or what it waits for. */
  function trainingSaid({ action, joined, lora, samples }: TrainingStep) {
    if (lora) return `${lora.folder && `in ${lora.folder}, `}from step ${lora.step}`
    if (samples) return samplesText(samples.steps)
    if (action === 'train') return joined ? 'on the pod there is' : 'waits for you'
    return ''
  }

  /** A link's last part, to name what it leads to: example.com/maps/kalmar.png -> kalmar.png */
  function lastPart(url: string) {
    try {
      const parts = new URL(url).pathname.split('/').filter(Boolean)
      return decodeURIComponent(parts.at(-1) ?? '') || host(url) || url
    } catch {
      return url
    }
  }
</script>

{#if step.kind === 'run'}
  <RunStep {step} />
{:else if step.kind === 'image'}
  <ImageStep
    {step}
    reply={reply.id}
    {at}
    {live}
    preview={chat.preview?.reply === reply.id && chat.preview.step === at ? chat.preview.src : undefined}
  />
{:else if step.kind === 'clone'}
  <!-- a git repository the server cloned for the code: where it is, once it is -->
  <StepLine
    state={step.state}
    icon="download"
    err={step.err}
    how={step.commit ? `at ${step.commit.slice(0, 7)}, ${byteSize(step.size ?? 0)}` : 'empty, no commits'}
    title={step.path && (step.commit ? `${step.path}, at ${step.commit}` : step.path)}
  >
    {stepVerb(step, { going: 'Clones', ok: 'Cloned', err: "Couldn't clone", stopped: 'Stopped cloning' })}
    <b>{step.repo}</b>{step.ref ? ` (${step.ref})` : ''}
  </StepLine>
{:else if step.kind === 'install'}
  <InstallStep {step} />
{:else if step.kind === 'map'}
  <MapStep {step} />
{:else if step.kind === 'download'}
  <!-- a file the server downloaded for the code: its name saves it, its site opens the
       link it came from (and, on hover, the one asked for, when a redirect led elsewhere) -->
  {@const from = step.finalUrl ?? step.url}
  {@const kept = downloaded(step)}
  <StepLine
    kind="download"
    state={step.state}
    icon="download"
    err={step.err}
    how={`${step.mime}, ${byteSize(step.size ?? 0)}`}
  >
    {stepVerb(step, {
      going: 'Downloads',
      ok: 'Downloaded',
      err: "Couldn't download",
      stopped: 'Stopped downloading',
    })}
    {#if kept}
      <button class="filelink" title="Save {kept.name}" onclick={() => saveOriginal(kept)}>{kept.name}</button>
    {:else}
      <b title={step.state === 'ok' ? 'Deleted since' : undefined}>{step.name ?? lastPart(step.url)}</b>
    {/if}
    {#if host(from)}
      from <a
        class="from"
        href={webUrl(from)}
        target="_blank"
        rel="noopener noreferrer"
        title={from === step.url ? from : `${from}\n(asked for ${step.url})`}>{host(from)}</a
      >
    {/if}
  </StepLine>
{:else if step.kind === 'imagesearch'}
  <!-- a search for pictures: the grid of those found is under the reply's work -->
  <StepLine
    state={step.state}
    icon="image"
    err={step.err}
    how={`${nf(step.pictures.length)} ${step.pictures.length === 1 ? 'picture' : 'pictures'}`}
  >
    Searches pictures of <b>{step.q}</b>{#if step.engine}{' '}with {step.engine}{/if}{#if step.page}, page {step.page}{/if}
  </StepLine>
{:else if step.kind === 'compact'}
  <!-- room made in the context between rounds: cleared results stay in the steps above -->
  <StepLine state={step.state} icon="layers" err={step.err} how="to make room in the context">
    {#if step.how === 'cleared'}
      Cleared <b>{step.results} older tool {step.results === 1 ? 'result' : 'results'}</b>
    {:else if step.how === 'shortened'}
      Shortened <b>the latest {step.results === 1 ? 'result' : `${step.results} results`}</b>, too long
    {:else if step.how === 'noted'}
      {stepVerb(step, { going: 'Writes', ok: 'Wrote', err: "Couldn't write", stopped: 'Stopped writing' })}
      <b>a note of its work so far</b>
    {:else}
      {stepVerb(step, {
        going: 'Summarizes',
        ok: 'Summarized',
        err: "Couldn't summarize",
        stopped: 'Stopped summarizing',
      })}
      <b>the earlier messages</b>
    {/if}
  </StepLine>
  {#if step.note}
    <details class="note">
      <summary>What it goes on from</summary>
      <Markdown text={step.note} />
    </details>
  {/if}
{:else if step.kind === 'unread'}
  <!-- a call that wasn't run: writing it may have taken a while, with nothing to show for it -->
  <StepLine
    state={step.state}
    icon="term"
    err={step.cut_off
      ? `not run: the output limit was reached after ${nf(step.chars)} ${step.chars === 1 ? 'character' : 'characters'}`
      : `not run: ${step.err}`}
  >
    A call to <b>{step.tool}</b>
    {step.cut_off ? 'was cut off' : "couldn't be read"}
  </StepLine>
{:else if step.kind === 'view'}
  <!-- a picture in the sandbox the model looked at, for itself: not one of the reply's
       pictures, so it shows here alone, small, and larger on a click -->
  {@const hash = step.hash}
  {#snippet seen()}
    <button class="viewed" title="Show what the model saw" onclick={() => (viewed = hash ?? null)}
      ><img use:storedPreview={hash ?? ''} alt="" /></button
    >
  {/snippet}
  <StepLine
    kind="view"
    state={step.state}
    icon="image"
    lead={hash ? seen : undefined}
    err={step.err}
    how={viewedSize(step)}
    title="{step.picture ? step.title || step.picture : step.path}: shown to the model alone"
  >
    {stepVerb(step, {
      going: 'Looks at',
      ok: 'Looked at',
      err: "Couldn't look at",
      stopped: 'Stopped looking at',
    })}
    <b>{step.picture ? step.title || `picture ${step.picture}` : fileName(step.path) || 'a picture'}</b>
  </StepLine>
{:else if step.kind === 'read'}
  <StepLine state={step.state} icon="file" err={step.err} how={`${nf(step.chars ?? 0)} characters`}>
    Reads <b>{step.file}</b> from {step.skill}
  </StepLine>
{:else if step.kind === 'document' && step.action === 'find'}
  <!-- the user's documents searched -->
  <StepLine state={step.state} icon="search" err={step.err} how={`${nf(step.found ?? 0)} found`}>
    Searches the documents{#if step.query}{' '}for <b>{step.query}</b>{/if}{#if step.document_type}{' '}of {step.document_type}{/if}
  </StepLine>
{:else if step.kind === 'document'}
  <!-- one of the user's documents read, which opens on the Documents page -->
  <StepLine
    state={step.state}
    icon="layers"
    err={step.err}
    how={`version ${step.version}, ${nf(step.chars ?? 0)} characters`}
  >
    Reads
    {#if step.id}
      <button
        class="wstep__link"
        title="Open it in Documents"
        onclick={() => {
          documentsView.open = step.id ?? null
          go('documents')
        }}><b>{step.topic}</b></button
      >
    {:else}<b>{step.topic}</b>{/if}
    {step.document_type}{#if step.path}, {step.path}{/if}
  </StepLine>
{:else if step.kind === 'proposal'}
  <!-- a change proposed to a document: its card, under the answer, is where the user settles it -->
  <StepLine state={step.state} icon="layers" err={step.err} how={step.new ? 'a new document' : proposalSize(step)}>
    Proposes {step.new ? 'a new' : 'a change to the'}
    {step.document_type} <b>{step.topic}</b>
  </StepLine>
{:else if step.kind === 'memory'}
  <MemoryLine {step} {live} />
{:else if step.kind === 'training'}
  <!-- LoRAs asked for: their card, under the answer, is where the user approves them. One saved
       may have something to say in `err` all the same: the place it went to instead -->
  <StepLine state={step.state} icon="layers" err={step.err} how={step.err || trainingSaid(step)}>
    {#if step.action === 'train'}Asks to train <b>{step.jobs.map((job) => job.name || job.dataset).join(', ')}</b>
    {:else if step.action === 'stop'}Stops <b>{step.name ?? 'the pod'}</b>
    {:else if step.action === 'save'}Saves <b>{step.lora?.as ?? step.name}</b> to ComfyUI
    {:else if step.action === 'samples'}Gets samples{#if step.name}{' '}of <b>{step.name}</b>{/if}
    {:else}Looks at the training{#if step.name}{' '}of <b>{step.name}</b>{/if}{/if}
  </StepLine>
{:else if step.kind === 'open' && step.mime}
  <!-- a file opened that isn't text: not read, only told what it is -->
  <StepLine
    state={step.state}
    icon="file"
    err={step.err}
    how={`${step.mime}, ${step.size == null ? 'size unknown' : byteSize(step.size)}`}
  >
    Opens <b title={step.url}>{lastPart(step.url)}</b>, a file
  </StepLine>
{:else if step.kind === 'open' || step.kind === 'search'}
  <StepLine
    state={step.state}
    icon={step.kind === 'open' ? 'link' : 'search'}
    err={step.err}
    how={step.kind === 'search' ? `${step.results.length} results` : `[${step.results[0]}]`}
  >
    {step.kind === 'open' ? 'Reads' : 'Searches'}
    <b>{step.kind === 'open' ? step.title || host(step.url) || step.url : step.q}</b
    >{#if step.engine}{' '}with {step.engine}{/if}{#if step.page}, page {step.page}{/if}
  </StepLine>
{:else}
  <!-- every kind is above: a new one is a type error here -->
  {noKind(step.kind)}
{/if}

{#if viewed !== null}
  <Lightbox images={[viewed]} bind:index={viewedAt} onclose={() => (viewed = null)} />
{/if}

<style>
  /* what the model wrote down of its work, for the user to look into */
  .note {
    margin: 2px 0 6px 24px;
    font-size: 13px;
    color: var(--ink-soft);
  }
  .note summary {
    cursor: pointer;
    color: var(--ink-muted);
  }
  /* a document read, which opens it on the Documents page */
  .wstep__link {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    cursor: pointer;
  }
  .wstep__link:hover b {
    text-decoration: underline;
  }
  /* a downloaded file's name, which saves it, and the site it came from */
  .from,
  .filelink {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .from {
    text-decoration: none;
  }
  .from:hover {
    text-decoration: underline;
  }
  .filelink {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-weight: 600;
    cursor: pointer;
    text-decoration: underline;
    text-decoration-color: var(--line);
    text-underline-offset: 2px;
  }
  .filelink:hover {
    text-decoration-color: currentColor;
  }
  /* what the model looked at, in place of the step's icon */
  .viewed {
    flex: none;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 4px;
    overflow: hidden;
    background: var(--surface);
    cursor: zoom-in;
  }
  .viewed:hover,
  .viewed:focus-visible {
    border-color: var(--accent);
  }
  .viewed img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
