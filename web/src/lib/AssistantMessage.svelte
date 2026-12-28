<script lang="ts">
  import BranchSwitch from './BranchSwitch.svelte'
  import { answeringHere, chat, compactNow, continueReply, regenerate } from './chat.svelte'
  import { PICTURE_TYPES } from './chat-files'
  import CopyButton from './CopyButton.svelte'
  import DeleteMessage from './DeleteMessage.svelte'
  import EditedMark from './EditedMark.svelte'
  import type { Msg } from './convs.svelte'
  import type { Finish } from './server-types'
  import { saveOriginal } from './export'
  import DeletedFiles from './DeletedFiles.svelte'
  import Icon from './Icon.svelte'
  import Lightbox from './Lightbox.svelte'
  import Markdown from './Markdown.svelte'
  import { codeBlocks, isHtmlPage } from './markdown'
  import MessageEditor from './MessageEditor.svelte'
  import { openPreview } from './preview.svelte'
  import Reasoning from './Reasoning.svelte'
  import { reasoningSaid } from './reasoning'
  import ImageSearchStep from './ImageSearchStep.svelte'
  import MapStep from './MapStep.svelte'
  import MemoryCards from './memories/MemoryCards.svelte'
  import ProposalCards from './documents/ProposalCards.svelte'
  import TrainingCard from './TrainingCard.svelte'
  import ReplySuggestions from './ReplySuggestions.svelte'
  import { storedPreview } from './stored-image'
  import { settings } from './settings.svelte'
  import { speechSetUp } from './kokoro-serve.svelte'
  import SpeakButton from './SpeakButton.svelte'
  import { speaking } from './speech-player.svelte'
  import { allSteps, phaseSaid, stepGoes, thoughtLength, took, turnFlow, turnParts } from './turn-work'
  import { byteSize, fmt, host, nf, webUrl } from './util'
  import WorkPanel from './WorkPanel.svelte'

  let {
    msg,
    last,
    streaming,
    siblings,
    onfork,
  }: {
    msg: Msg
    last: boolean
    streaming: boolean
    siblings: Msg[]
    /** opens the fork dialog at this reply */
    onfork: () => void
  } = $props()

  /** the ways a reply ends before it is done, which Continue goes on from: some are named beside
      it, with why; the others are said in a line of their own, or by the error */
  const CUT_SHORT: Partial<Record<Finish, { name: string; why: string } | null>> = {
    length: {
      name: 'Cut off',
      why: "The reply reached the output limit (or the end of the model's context) and was cut off.",
    },
    full: {
      name: 'Context full',
      why: "The next round wouldn't have fit in the model's context, so the reply stopped there.",
    },
    limit: null,
    aborted: null,
    error: null,
    incomplete: null,
  }

  const waiting = $derived(streaming && !msg.content && !msg.reasoning && !msg.steps?.length)
  const s = $derived(msg.stats)

  // whole web pages in the reply (finished code blocks), each openable in the side panel
  const pages = $derived(codeBlocks(msg.content).filter(isHtmlPage))
  const pageName = (k: number) => (pages.length > 1 ? `page-${k + 1}.html` : 'page.html')
  const kilobytes = (text: string) => fmt(new Blob([text]).size / 1024) + ' KB'

  /** the reply's text is being edited, in place of the reply */
  let editing = $state(false)

  // the files the code it ran wrote: pictures are shown too
  const pictures = $derived((msg.files ?? []).filter((f) => PICTURE_TYPES.includes(f.mime)))
  /** the picture shown large, by its place among them */
  let enlarged = $state<number | null>(null)

  /** the reply's work, round by round, and its answer: a reply that took steps shows its work
      in a panel of its own (WorkPanel.svelte), and its answer under it */
  const parts = $derived(turnParts(msg, streaming))
  const hasWork = $derived(!!msg.steps?.length)
  /** the work drawn between the text, each stretch where it was done, rather than in one panel
      above the answer (settings.workView); while the reply is edited, in one panel */
  const between = $derived(hasWork && settings.workView === 'between' && !editing)
  const flow = $derived(between ? turnFlow(parts) : [])
  /** the whole turn's counts, under the answer once written, when the work is between the text */
  const totals = $derived.by(() => {
    const steps = allSteps(parts.work)
    return {
      rounds: parts.work.filter((r) => r.steps.length).length,
      steps: steps.length,
      failed: steps.filter(({ step }) => stepGoes(step) === 'err').length,
      thought: thoughtLength(parts.work),
    }
  })
  /** what it asked to train, each with its card; or, when it only looked at how that goes, the
   * last look */
  const trainings = $derived.by(() => {
    const steps = (msg.steps ?? []).flatMap((step) =>
      step.kind === 'training' && step.state === 'ok' && (step.action === 'train' || step.action === 'status')
        ? [step]
        : [],
    )
    const asked = steps.filter((step) => step.ask)
    return asked.length ? asked : steps.slice(-1)
  })
  /** the changes to documents it proposed, for the user to settle under the answer */
  const proposed = $derived(
    (msg.steps ?? []).flatMap((step) =>
      step.kind === 'proposal' && step.state === 'ok' && step.proposal ? [step.proposal] : [],
    ),
  )
  /** what it asked to remember or forget, for the user to settle under the answer */
  const remembering = $derived(
    (msg.steps ?? []).flatMap((step) =>
      step.kind === 'memory' && step.state === 'ok' && step.waits && step.change ? [step.change] : [],
    ),
  )
</script>

<div class="msg-asst" id="msg-{msg.id}" class:live={streaming}>
  {#if msg.reasoning && !hasWork}
    <Reasoning {msg} {streaming} />
  {/if}

  {#if msg.skills?.length}
    <div class="wsteps">
      {#each msg.skills as skill (skill.name)}
        <div class="wstep is-ok used-skill">
          <Icon name="spark2" size="sm" />
          <span>Uses the skill <b>{skill.name}</b></span>
          <small>{skill.chosen ? 'chosen by you' : 'chosen by the model'}</small>
        </div>
      {/each}
    </div>
  {/if}

  {#if between}
    {#each flow as part, i (i)}
      {@const newest = streaming && i === flow.length - 1}
      {#if part.kind === 'work'}
        <WorkPanel {msg} work={part.rounds} turn={parts.work} streaming={newest} />
        {#each part.rounds as round, r (r)}
          {#each round.steps as { step, at } (at)}
            {#if step.kind === 'map'}
              <MapStep {step} />
            {:else if step.kind === 'imagesearch'}
              <ImageSearchStep {step} />
            {/if}
          {/each}
        {/each}
      {:else}
        <Markdown text={part.text} sources={msg.sources} streaming={newest} />
      {/if}
    {/each}
    {#if streaming && chat.phase === 'calling' && flow.at(-1)?.kind === 'text'}
      <div class="status-line">
        <span class="dots"><i></i><i></i><i></i></span>Writing the calls to its tools
      </div>
    {/if}
  {:else if hasWork}
    <WorkPanel {msg} work={parts.work} {streaming} />
    {#each msg.steps ?? [] as step, i (i)}
      {#if step.kind === 'map'}
        <MapStep {step} />
      {:else if step.kind === 'imagesearch'}
        <ImageSearchStep {step} />
      {/if}
    {/each}
  {:else if streaming && chat.phase === 'calling'}
    <!-- the arguments stream unseen: a picture's prompt can take the model a minute to write -->
    <div class="status-line">
      <span class="dots"><i></i><i></i><i></i></span>Writing the calls to its tools
    </div>
  {:else if waiting}
    <div class="status-line">
      <span class="dots"><i></i><i></i><i></i></span>{phaseSaid(chat.phase)}
    </div>
  {/if}

  {#if editing}
    <MessageEditor {msg} onclose={() => (editing = false)} />
  {:else if !between}
    <Markdown text={parts.answer} sources={msg.sources} {streaming} />
  {/if}

  {#if proposed.length}
    <ProposalCards ids={proposed} />
  {/if}
  {#if remembering.length}
    <MemoryCards ids={remembering} />
  {/if}
  {#each trainings as step (step.ask ?? '')}<TrainingCard {step} />{/each}

  {#if msg.files?.length}
    <div class="outfiles">
      {#if pictures.length}
        <div class="outpics">
          {#each pictures as f, k (k)}
            <button class="outpic" title="Show {f.name} larger" onclick={() => (enlarged = k)}
              ><img use:storedPreview={f.hash} alt={f.name} /></button
            >
          {/each}
        </div>
      {/if}
      <div class="outchips">
        {#each msg.files as f, k (k)}
          <button class="outchip" data-attachment={f.hash} title="Save {f.name} ({byteSize(f.size)})" onclick={() => saveOriginal(f)}
            ><Icon name="download" size="xs" /><span>{f.name}</span><small>{byteSize(f.size)}</small></button
          >
        {/each}
      </div>
    </div>
  {/if}
  {#if msg.deleted?.length}
    <DeletedFiles deleted={msg.deleted} />
  {/if}
  {#if enlarged !== null}
    <Lightbox
      images={pictures.map((f) => f.hash)}
      bind:index={enlarged}
      onclose={() => (enlarged = null)}
    />
  {/if}

  {#each pages as page, k (k)}
    <div class="artifact-card">
      <span class="filetag">HTML</span>
      <span class="artifact-card__text"><b>{pageName(k)}</b><small>{kilobytes(page.text)}</small></span>
      <button class="openbtn" onclick={() => openPreview(page.text, pageName(k))}>Open</button>
    </div>
  {/each}

  {#if msg.finish === 'full'}
    <!-- the next round wouldn't have fit in the model's context, and no room could be made -->
    <p class="ended">The context is full. Summarize the earlier messages, or continue: older tool results make room.</p>
  {:else if msg.finish === 'limit'}
    <!-- it went on calling tools in the round it was asked to answer in -->
    <p class="ended">The answer used all its tool calls before it was done. Continue gives it more.</p>
  {:else if msg.finish === 'aborted'}
    <p class="ended">Stopped.</p>
  {:else if msg.finish === 'incomplete'}
    <p class="ended">The stream ended before the reply was finished.</p>
  {/if}
  {#if msg.error}
    <div class="notice failure">{msg.error}</div>
  {/if}
  {#if msg.finish && msg.finish in CUT_SHORT}
    {@const cut = CUT_SHORT[msg.finish]}
    {#if cut || (last && !streaming)}
      <div class="cut-off">
        {#if cut}<span class="trunc" title={cut.why}>{cut.name}</span>{/if}
        {#if last && !streaming}
          {#if msg.finish === 'full'}
            <button class="sbtn" disabled={chat.busy} onclick={() => compactNow()}>Summarize now</button>
          {/if}
          <button
            class="sbtn"
            disabled={chat.busy}
            title="Go on from where the reply stopped."
            onclick={continueReply}><Icon name="cont" size="sm" />Continue</button
          >
        {/if}
      </div>
    {/if}
  {/if}

  {#if msg.sources?.length}
    <details class="wsrc">
      <summary><Icon name="link" size="sm" />Sources · {msg.sources.length}<Icon name="chev" size="sm" /></summary>
      <ol>
        {#each msg.sources as src, i (i)}
          <li>
            <a href={webUrl(src.url)} target="_blank" rel="noopener">{src.title || src.url}</a>
            <small>{host(src.url)}</small>
          </li>
        {/each}
      </ol>
    </details>
  {/if}

  {#if between && !streaming}
    <div class="work-totals">
      <Icon name="layers" size="xs" />
      <span>Worked{#if s?.took != null}{' for '}<b>{took(s.took)}</b>{/if}</span>
      {#if totals.rounds > 1}<span>{totals.rounds} rounds</span>{/if}
      <span>{totals.steps} {totals.steps === 1 ? 'step' : 'steps'}</span>
      {#if totals.failed}<span class="failed">{totals.failed} failed</span>{/if}
      {#if totals.thought}<span>{nf(totals.thought)} characters of thought</span>{/if}
    </div>
  {/if}

  {#if streaming && speaking.message === msg.id}
    <div class="msg-actions"><SpeakButton id={msg.id} text={msg.content} /></div>
  {/if}
  {#if !streaming && !editing}
    <div class="msg-actions">
      <BranchSwitch {msg} {siblings} />
      <CopyButton text={parts.answer || msg.content} title="Copy reply" />
      {#if speechSetUp()}<SpeakButton id={msg.id} text={parts.answer || msg.content} />{/if}
      {#if last}
        <button
          class="btn-icon"
          title={chat.busy ? 'Nektar is answering in another chat' : 'Write the reply again'}
          disabled={chat.busy}
          onclick={regenerate}><Icon name="retry" size="sm" /></button
        >
      {/if}
      <button
        class="btn-icon"
        title={answeringHere() ? 'Nektar is answering in this chat' : 'Edit the reply'}
        disabled={answeringHere()}
        onclick={() => (editing = true)}><Icon name="edit" size="sm" /></button
      >
      <button
        class="btn-icon"
        title={answeringHere() ? 'Nektar is answering in this chat' : 'Fork the conversation'}
        disabled={answeringHere()}
        onclick={onfork}><Icon name="fork" size="sm" /></button
      >
      <DeleteMessage {msg} />
      <EditedMark when={msg.edited} />
    </div>
    {#if s}
      <div class="msg-stats">
        {#if s.pps}<span><b>{fmt(s.pps)}</b> pp/s</span>{/if}
        {#if s.tps}<span><b>{s.approx ? '~' : ''}{fmt(s.tps)}</b> tok/s</span>{/if}
        {#if s.out != null}<span><b>{s.approx ? '~' : ''}{nf(s.out)}</b> tokens written</span>{/if}
        {#if s.prompt != null}
          <span><b>{nf(s.prompt)}</b> prompt tokens{#if s.cached}&nbsp;({nf(s.cached)} cached){/if}</span>
        {/if}
        {#if s.load}<span>model loaded in <b>{fmt(s.load)} s</b></span>{/if}
        {#if s.ttft != null}<span>first token after <b>{fmt(s.ttft)} s</b></span>{/if}
        {#if s.reasoning}<span>{reasoningSaid(s.reasoning)}</span>{/if}
      </div>
    {/if}
    {#if last && msg.suggestions?.length && !answeringHere()}
      <ReplySuggestions suggestions={msg.suggestions} />
    {/if}
  {/if}
</div>

<style>
  .ended {
    color: var(--ink-muted);
    font-size: 13.5px;
    margin: 0;
  }

  /* an error may run over lines: a model that failed to load has the log's lines that say why */
  .failure {
    border-color: var(--del);
    color: var(--del);
    white-space: pre-line;
  }

  .msg-asst {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    max-width: 100%;
    color: var(--ink-soft);
  }
  /* bold text in the reply and its reasoning (Markdown.svelte's and Reasoning.svelte's) */
  .msg-asst :global(strong) {
    color: var(--ink);
  }
  /* the skills the reply loaded, a line each */
  .wsteps {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .wstep {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--ink-muted);
    min-width: 0;
  }
  .wstep span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .wstep b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .wstep small {
    margin-left: auto;
    flex: none;
    font-size: 11.5px;
  }
  /* the sources of a reply that searched the web */
  .wsrc {
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    padding: 0 12px;
    font-size: 13px;
  }
  .wsrc > summary {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 0;
    cursor: pointer;
    user-select: none;
    -webkit-user-select: none;
    list-style: none;
    color: var(--ink-muted);
    font-weight: 600;
  }
  .wsrc > summary::-webkit-details-marker {
    display: none;
  }
  /* the chevron points right while the list is closed, and turns down as it opens */
  .wsrc > summary > :global(.ic:last-child) {
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .wsrc[open] > summary > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .wsrc > summary > :global(.ic:last-child) {
      transition: none;
    }
  }
  .wsrc ol {
    margin: 0 0 10px;
    padding-left: 22px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .wsrc li a {
    color: var(--accent-text);
    overflow-wrap: anywhere;
  }
  .wsrc li small {
    margin-left: 8px;
    color: var(--ink-muted);
  }

  /* the files the code wrote: pictures, and a chip to save each */
  .outfiles {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .outpics {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .outpic {
    padding: 0;
    border: 0;
    background: none;
    cursor: zoom-in;
  }
  .outpic img {
    display: block;
    max-width: 320px;
    max-height: 240px;
    border-radius: 10px;
    border: 1px solid var(--line);
    background: var(--surface);
  }
  .outpic:hover img,
  .outpic:focus-visible img {
    border-color: var(--accent);
  }
  .outchips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .outchip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 4px 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font: inherit;
    font-size: 12.5px;
    color: var(--ink-soft);
    cursor: pointer;
  }
  .outchip span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .outchip small {
    flex: none;
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .outchip:hover,
  .outchip:focus-visible {
    border-color: var(--accent);
    color: var(--ink);
  }

  /* a web page in the reply, to open in the side panel */
  .artifact-card {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
    max-width: 100%;
    padding: 13px 13px 13px 16px;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
  }
  .artifact-card:hover {
    border-color: color-mix(in srgb, var(--accent) 50%, var(--line));
  }
  .filetag {
    display: grid;
    place-items: center;
    min-width: 50px;
    height: 32px;
    padding: 0 8px;
    border-radius: 9px;
    border: 1px solid var(--line);
    background: var(--surface-2);
    font-size: 11px;
    font-weight: 900;
    letter-spacing: 0.04em;
  }
  .artifact-card__text {
    flex: 1;
    min-width: 0;
  }
  .artifact-card__text b {
    display: block;
  }
  .artifact-card__text small {
    color: var(--ink-muted);
    font-size: 13px;
  }
  .openbtn {
    height: 36px;
    padding: 0 16px;
    border-radius: 11px;
    border: 1.5px solid var(--line);
    background: var(--surface);
    font-weight: 700;
    font-size: 14px;
    cursor: pointer;
  }
  .openbtn:hover {
    background: var(--surface-2);
  }

  .trunc {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 9px;
    border-radius: 999px;
    background: var(--warn-tint);
    color: var(--warn-text);
    font-size: 12px;
    font-weight: 700;
    cursor: help;
    align-self: flex-start;
  }
  .cut-off {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .cut-off .sbtn {
    height: 28px;
    padding: 0 10px;
    font-size: 12.5px;
  }
  .msg-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    margin-left: -8px;
  }
  .msg-actions .btn-icon {
    width: 32px;
    height: 32px;
  }
  /* the turn's work in a line, under its answer, when the work is drawn between the text */
  .work-totals {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: 12px;
    color: var(--ink-muted);
    font-variant-numeric: tabular-nums;
  }
  .work-totals b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .work-totals .failed {
    color: var(--del);
    font-weight: 600;
  }
  .msg-stats {
    display: flex;
    gap: 12px;
    flex-wrap: wrap;
    font-size: 12px;
    color: var(--ink-muted);
    font-variant-numeric: tabular-nums;
  }
  .msg-stats b {
    color: var(--ink-soft);
    font-weight: 600;
  }
</style>
