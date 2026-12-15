<script lang="ts">
  import BranchSwitch from './BranchSwitch.svelte'
  import { answeringHere, chat, compactNow, continueReply, regenerate } from './chat.svelte'
  import { PICTURE_TYPES } from './chat-files'
  import CopyButton from './CopyButton.svelte'
  import DeleteMessage from './DeleteMessage.svelte'
  import EditedMark from './EditedMark.svelte'
  import type { DownloadStep, Msg, StoredFile } from './convs.svelte'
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
  import ImageStep from './ImageStep.svelte'
  import InstallStep from './InstallStep.svelte'
  import MapStep from './MapStep.svelte'
  import RunStep from './RunStep.svelte'
  import { storedPreview } from './stored-image'
  import { byteSize, fmt, host, nf, webUrl } from './util'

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
  /** a picture the model looked at, shown large: its hash */
  let viewed = $state<string | null>(null)
  let viewedAt = $state(0)

  /** The file a download step kept, to save, as the reply's files have it: none until it is
      kept, or once it's deleted. */
  function downloaded(step: DownloadStep): StoredFile | null {
    if (step.state !== 'ok' || !step.hash) return null
    const files = msg.files ?? []
    return (
      files.find((f) => f.hash === step.hash && f.name === step.name) ??
      files.find((f) => f.hash === step.hash) ??
      null
    )
  }

  /** A path's last part, to name the file: /work/out/crop.png -> crop.png */
  const fileName = (path: string) => path.split('/').filter(Boolean).at(-1) ?? path

  /** A picture's width and height, as a step says them: 2000×100 */
  const pixels = ([width, height]: [number, number]) => `${width}×${height}`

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

<div class="msg-asst" id="msg-{msg.id}" class:live={streaming}>
  {#if msg.reasoning}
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

  {#if msg.steps?.length}
    <div class="wsteps">
      {#each msg.steps as step, i (i)}
        {#if step.kind === 'run'}
          <RunStep {step} />
        {:else if step.kind === 'image'}
          <ImageStep
            {step}
            reply={msg.id}
            at={i}
            live={streaming}
            preview={chat.preview?.reply === msg.id && chat.preview.step === i ? chat.preview.src : undefined}
          />
        {:else if step.kind === 'clone'}
          <!-- a git repository the server cloned for the code: where it is, once it is -->
          <div class="wstep is-{step.state}" title={step.path && (step.commit ? `${step.path}, at ${step.commit}` : step.path)}>
            <Icon name="download" size="sm" />
            <span>
              {step.state === 'run'
                ? 'Clones'
                : step.state === 'err'
                  ? "Couldn't clone"
                  : step.state === 'stopped'
                    ? 'Stopped cloning'
                    : 'Cloned'}
              <b>{step.repo}</b>{step.ref ? ` (${step.ref})` : ''}
            </span>
            <small>
              {#if step.state === 'run'}<span class="dots"><i></i><i></i><i></i></span>
              {:else if step.state === 'err'}{step.err}
              {:else if step.state === 'stopped'}stopped by you
              {:else if !step.commit}empty, no commits
              {:else}at {step.commit.slice(0, 7)}, {byteSize(step.size ?? 0)}{/if}
            </small>
          </div>
        {:else if step.kind === 'install'}
          <InstallStep {step} />
        {:else if step.kind === 'map'}
          <MapStep {step} />
        {:else if step.kind === 'download'}
          <!-- a file the server downloaded for the code: its name saves it, its site opens the
               link it came from (and, on hover, the one asked for, when a redirect led elsewhere) -->
          {@const from = step.finalUrl ?? step.url}
          {@const kept = downloaded(step)}
          <div class="wstep download is-{step.state}">
            <Icon name="download" size="sm" />
            <span>
              {step.state === 'run'
                ? 'Downloads'
                : step.state === 'err'
                  ? "Couldn't download"
                  : step.state === 'stopped'
                    ? 'Stopped downloading'
                    : 'Downloaded'}
              {#if kept}
                <button class="filelink" title="Save {kept.name}" onclick={() => saveOriginal(kept)}>{kept.name}</button>
              {:else}
                <b title={step.state === 'ok' ? 'Deleted since' : undefined}>{step.name ?? lastPart(step.url)}</b>
              {/if}
              {#if host(from)}
                from <a
                  href={webUrl(from)}
                  target="_blank"
                  rel="noopener noreferrer"
                  title={from === step.url ? from : `${from}\n(asked for ${step.url})`}>{host(from)}</a
                >
              {/if}
            </span>
            <small>
              {#if step.state === 'run'}<span class="dots"><i></i><i></i><i></i></span>
              {:else if step.state === 'err'}{step.err}
              {:else if step.state === 'stopped'}stopped by you
              {:else}{step.mime}, {byteSize(step.size ?? 0)}{/if}
            </small>
          </div>
        {:else if step.kind === 'compact'}
          <!-- room made in the context between rounds: cleared results stay in the steps above -->
          <div class="wstep is-{step.state}">
            <Icon name="layers" size="sm" />
            <span>
              {#if step.how === 'cleared'}
                Cleared <b>{step.results} older tool {step.results === 1 ? 'result' : 'results'}</b>
              {:else}
                {step.state === 'run'
                  ? 'Summarizes'
                  : step.state === 'err'
                    ? "Couldn't summarize"
                    : step.state === 'stopped'
                      ? 'Stopped summarizing'
                      : 'Summarized'}
                <b>the earlier messages</b>
              {/if}
            </span>
            <small>
              {#if step.state === 'run'}<span class="dots"><i></i><i></i><i></i></span>
              {:else if step.state === 'err'}{step.err}
              {:else if step.state === 'stopped'}stopped by you
              {:else}to make room in the context{/if}
            </small>
          </div>
        {:else if step.kind === 'view'}
          <!-- a picture in the sandbox the model looked at, for itself: not one of the reply's
               pictures, so it shows here alone, small, and larger on a click -->
          <div class="wstep view is-{step.state}" title="{step.path}: shown to the model alone">
            {#if step.hash}
              {@const hash = step.hash}
              <button class="viewed" title="Show what the model saw" onclick={() => (viewed = hash)}
                ><img use:storedPreview={hash} alt="" /></button
              >
            {:else}
              <Icon name="image" size="sm" />
            {/if}
            <span>
              {step.state === 'run'
                ? 'Looks at'
                : step.state === 'err'
                  ? "Couldn't look at"
                  : step.state === 'stopped'
                    ? 'Stopped looking at'
                    : 'Looked at'}
              <b>{fileName(step.path) || 'a picture'}</b>
            </span>
            <small>
              {#if step.state === 'run'}<span class="dots"><i></i><i></i><i></i></span>
              {:else if step.state === 'err'}{step.err}
              {:else if step.state === 'stopped'}stopped by you
              {:else if step.size && step.shown}{pixels(step.size)}, seen at {pixels(step.shown)}
              {:else if step.size}{pixels(step.size)}{/if}
            </small>
          </div>
        {:else if step.kind === 'read'}
          <div class="wstep is-{step.state}">
            <Icon name="file" size="sm" />
            <span>Reads <b>{step.file}</b> from {step.skill}</span>
            <small>{step.state === 'err' ? step.err : nf(step.chars ?? 0) + ' characters'}</small>
          </div>
        {:else if step.kind === 'open' && step.mime}
          <!-- a file opened that isn't text: not read, only told what it is -->
          <div class="wstep is-{step.state}">
            <Icon name="file" size="sm" />
            <span>Opens <b title={step.url}>{lastPart(step.url)}</b>, a file</span>
            <small>{step.mime}, {step.size == null ? 'size unknown' : byteSize(step.size)}</small>
          </div>
        {:else}
          <div class="wstep is-{step.state}">
            <Icon name={step.kind === 'open' ? 'link' : 'search'} size="sm" />
            <span>
              {step.kind === 'open' ? 'Reads' : 'Searches'}
              <b>{step.kind === 'open' ? step.title || host(step.url) || step.url : step.q}</b>
            </span>
            <small>
              {#if step.state === 'run'}<span class="dots"><i></i><i></i><i></i></span>
              {:else if step.state === 'err'}{step.err}
              {:else if step.state === 'stopped'}stopped by you
              {:else if step.kind === 'search'}{step.results.length} results
              {:else}[{step.results[0]}]{/if}
            </small>
          </div>
        {/if}
      {/each}
    </div>
  {/if}

  {#if streaming && chat.phase === 'calling'}
    <!-- the arguments stream unseen: a picture's prompt can take the model a minute to write -->
    <div class="status-line">
      <span class="dots"><i></i><i></i><i></i></span>Writing the calls to its tools
    </div>
  {:else if waiting}
    <div class="status-line">
      <span class="dots"><i></i><i></i><i></i></span>{chat.phase === 'searching'
        ? 'Searching the web'
        : chat.phase === 'locating'
          ? 'Finding places'
          : chat.phase === 'running'
          ? 'Running code'
          : chat.phase === 'cloning'
          ? 'Cloning a repository'
          : chat.phase === 'installing'
          ? 'Installing packages'
          : chat.phase === 'downloading'
          ? 'Downloading a file'
          : chat.phase === 'generating'
          ? 'Making a picture'
          : chat.phase === 'summarizing'
          ? 'Summarizing the earlier messages'
          : chat.phase === 'waiting'
          ? 'Waiting for ComfyUI to finish its images'
          : chat.phase === 'loading'
          ? 'Loading the model'
          : 'Reading the prompt'}
    </div>
  {/if}

  {#if editing}
    <MessageEditor {msg} onclose={() => (editing = false)} />
  {:else}
    <Markdown text={msg.content} sources={msg.sources} {streaming} />
  {/if}

  {#if msg.files?.length}
    <div class="outfiles">
      {#if pictures.length}
        <div class="outpics">
          {#each pictures as f, k (f.hash)}
            <button class="outpic" title="Show {f.name} larger" onclick={() => (enlarged = k)}
              ><img use:storedPreview={f.hash} alt={f.name} /></button
            >
          {/each}
        </div>
      {/if}
      <div class="outchips">
        {#each msg.files as f (f.hash)}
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
  {#if viewed !== null}
    <Lightbox images={[viewed]} bind:index={viewedAt} onclose={() => (viewed = null)} />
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

  {#if msg.finish === 'length'}
    <div class="cut-off">
      <span class="trunc" title="The reply reached the output limit (or the end of the model's context) and was cut off."
        >Cut off</span
      >
      {#if last && !streaming}
        <button
          class="sbtn"
          disabled={chat.busy}
          title="Go on from where the reply stopped. When the context is full, the earlier messages are summarized first."
          onclick={continueReply}><Icon name="cont" size="sm" />Continue</button
        >
      {/if}
    </div>
  {:else if msg.finish === 'full'}
    <!-- the next round wouldn't have fit in the model's context, and no room could be made -->
    <div class="cut-off">
      <span class="trunc" title="The next round wouldn't have fit in the model's context, so the reply stopped there."
        >Context full</span
      >
      {#if last && !streaming}
        <button class="sbtn" disabled={chat.busy} onclick={() => compactNow()}>Summarize now</button>
        <button
          class="sbtn"
          disabled={chat.busy}
          title="Go on from where the reply stopped, without tools."
          onclick={continueReply}><Icon name="cont" size="sm" />Continue</button
        >
      {/if}
    </div>
    <p class="muted" style="font-size:13.5px;margin:0">
      The context is full. Summarize the earlier messages (Summarize now) and continue, or start a new chat.
    </p>
  {:else if msg.finish === 'aborted'}
    <p class="muted" style="font-size:13.5px;margin:0">Stopped.</p>
  {:else if msg.finish === 'incomplete'}
    <p class="muted" style="font-size:13.5px;margin:0">The stream ended before the reply was finished.</p>
  {/if}
  {#if msg.error}
    <div class="notice failure">{msg.error}</div>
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

  {#if !streaming && !editing}
    <div class="msg-actions">
      <BranchSwitch {msg} {siblings} />
      <CopyButton text={msg.content} title="Copy reply" />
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
  {/if}
</div>

<style>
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
  /* web search: the steps, and the sources */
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
  /* a failed step keeps its query, and says why on the line below, as long as it takes */
  .wstep.is-err {
    flex-wrap: wrap;
    row-gap: 2px;
  }
  /* beside its icon, however narrow: the reason takes the next line */
  .wstep.is-err span {
    flex: 1 1 0;
  }
  .wstep.is-err small {
    flex: 1 1 100%;
    margin-left: 24px; /* under the query, past the icon and the gap */
    color: var(--del);
  }
  /* a downloaded file's name, which saves it, and the site it came from */
  .wstep.download a,
  .filelink {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .wstep.download a {
    text-decoration: none;
  }
  .wstep.download a:hover {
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
