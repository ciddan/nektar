<script lang="ts">
  // The user's message in a conversation: what was attached to it, its text, and its actions.
  // As Markdown, like a reply (AssistantMessage.svelte), but without citations or the HTML page
  // preview; editing and Copy keep the raw text.
  import BranchSwitch from './BranchSwitch.svelte'
  import { answeringHere } from './turn-state.svelte'
  import type { Msg, StoredFile } from './conv-types'
  import CopyButton from './CopyButton.svelte'
  import DeleteMessage from './DeleteMessage.svelte'
  import EditedMark from './EditedMark.svelte'
  import { saveOriginal } from './export'
  import DeletedFiles from './DeletedFiles.svelte'
  import Icon from './Icon.svelte'
  import Markdown from './Markdown.svelte'
  import MessageEditor from './MessageEditor.svelte'
  import { storedPreview } from './stored-image'
  import { byteSize } from './util'

  let {
    msg,
    siblings,
    editing,
    onedit,
    onfork,
    onenlarge,
  }: {
    msg: Msg
    /** the messages beside it, as branches */
    siblings: Msg[]
    /** its text is being edited, in place: one message at a time, so the thread keeps which */
    editing: boolean
    /** asks to edit it, or says the editing is over */
    onedit: (editing: boolean) => void
    onfork: () => void
    /** asks to show its pictures large, from the one clicked */
    onenlarge: (index: number) => void
  } = $props()

  /** while a reply is written here, the conversation can't be changed under it */
  const busy = $derived(answeringHere())
  /** the originals without a document's chip: the pictures', and files attached for code only */
  const otherFiles = $derived(msg.files?.filter((f) => !msg.docs?.some((d) => d.name === f.name)) ?? [])
</script>

<div class="turn-user" id="msg-{msg.id}">
  <div class="msg-user" class:msg-user--editing={editing} role="article" aria-label="Question">
    {#if msg.docs?.length || msg.files?.length}
      <div class="msgdocs">
        {#each msg.docs ?? [] as d, k (k)}
          {@const pages = d.pages ? ` · ${d.pages} ${d.pages === 1 ? 'page' : 'pages'}` : ''}
          {@const original = msg.files?.find((f) => f.name === d.name)}
          {#if original}
            {@render savable(original, pages)}
          {:else}
            <span class="msgdoc" title={d.name}><Icon name="file" size="xs" />{d.name}{pages}</span>
          {/if}
        {/each}
        {#each otherFiles as f, k (k)}
          {@render savable(f, '')}
        {/each}
      </div>
    {/if}
    {#each msg.images ?? [] as hash, k (k)}
      <button class="msgimg" title="Show the picture larger" onclick={() => onenlarge(k)}
        ><img use:storedPreview={hash} alt="Attached" /></button
      >
    {/each}
    {#if msg.deleted?.length}
      <div class="msg-user__deleted"><DeletedFiles deleted={msg.deleted} /></div>
    {/if}
    {#if editing}
      <MessageEditor {msg} onclose={() => onedit(false)} />
    {:else if msg.content}
      <div class="msg-user__text"><Markdown text={msg.content} /></div>
    {/if}
  </div>
  {#if !editing}
    <div class="msg-user__actions">
      <EditedMark when={msg.edited} />
      <BranchSwitch {msg} {siblings} />
      <span class="on-hover">
        <CopyButton text={msg.content} title="Copy message" />
        <!-- while Nektar answers here, an edit sent again waits in the queue -->
        <button class="btn-icon" title="Edit the message" onclick={() => onedit(true)}
          ><Icon name="edit" size="sm" /></button
        >
        <button
          class="btn-icon"
          title={busy ? 'Nektar is answering in this chat' : 'Fork the conversation'}
          disabled={busy}
          onclick={onfork}><Icon name="fork" size="sm" /></button
        >
        <DeleteMessage {msg} />
      </span>
    </div>
  {/if}
</div>

<!-- an original kept of what was attached: a click saves it as it was -->
{#snippet savable(file: StoredFile, detail: string)}
  <button
    class="msgdoc msgdoc--save"
    data-attachment={file.hash}
    title="Save {file.name} as it was attached ({byteSize(file.size)})"
    onclick={() => saveOriginal(file)}><Icon name="download" size="xs" />{file.name}{detail}</button
  >
{/snippet}

<style>
  .turn-user {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
  }
  .msg-user__actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .msg-user__actions :global(.btn-icon) {
    width: 32px;
    height: 32px;
  }
  .msg-user__actions .on-hover {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }
  /* with a pointer, a question's actions show when it is hovered or focused; on a touchscreen,
     always */
  @media (hover: hover) {
    .turn-user:not(:hover, :focus-within) .on-hover {
      opacity: 0;
    }
  }
  .msg-user {
    align-self: flex-end;
    max-width: 85%;
    padding: 11px 16px;
    border-radius: 18px 18px 6px 18px;
    background: var(--surface-2);
    border: 1px solid var(--line-soft);
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  /* A question's Markdown: closer and plainer than a reply's, so a short question looks like
     plain text. Inline code takes the page's surface, as the bubble already has --surface-2. */
  .msg-user__text {
    min-width: 0;
  }
  .msg-user__text :global(.md) {
    gap: 8px;
    line-height: inherit;
  }
  .msg-user__text :global(code.inl) {
    background: var(--surface);
  }
  .msg-user--editing {
    width: 85%;
  }
  /* On a phone, a question takes the thread's whole width, as a reply does, so its code and
     tables have room; its background and border tell it from a reply. */
  @media (max-width: 700px) {
    .msg-user {
      width: 100%;
      max-width: 100%;
    }
  }
  .msgimg {
    display: block;
    padding: 0;
    margin-bottom: 8px;
    border: 0;
    background: none;
    cursor: zoom-in;
  }
  .msgimg img {
    display: block;
    max-width: 240px;
    max-height: 200px;
    border-radius: 10px;
    border: 1px solid var(--line);
  }
  .msgimg:hover img,
  .msgimg:focus-visible img {
    border-color: var(--accent);
  }
  .msg-user__deleted {
    margin-bottom: 8px;
  }
  .msgdocs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 8px;
    white-space: normal;
  }
  .msgdoc--save {
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
  }
  .msgdoc--save:hover,
  .msgdoc--save:focus-visible {
    border-color: var(--accent);
    color: var(--ink);
  }
  .msgdoc {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 4px 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 12.5px;
    color: var(--ink-soft);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
