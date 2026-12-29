<script lang="ts">
  // The Monitor's "Context of the last turn": how full the turn left the model's context, and
  // what filled it. The model counts the prompt only as a whole. A llama.cpp model's tokenizer
  // counts each part too, when the Monitor first asks for the turn: what the whole has beyond the
  // parts is the chat template's own tokens, and the pictures', which the router tells apart by
  // counting the request again without them. Otherwise the server guesses each part from its size
  // (prompt_parts.rs), and the parts here are those guesses scaled to the model's count. The reply
  // is the model's own count.
  import type { PromptParts } from '../monitor-api'
  import { COMPACT_AT } from '../context.svelte'
  import { settings } from '../settings.svelte'
  import { fmt } from '../util'
  import type { ProfiledTurn } from './phases'

  let { turn, size }: { turn: ProfiledTurn | undefined; size: number } = $props()

  const PARTS: { key: keyof PromptParts; name: string; help: string }[] = [
    { key: 'system', name: 'System prompt', help: 'the system prompt the conversation chose' },
    { key: 'memories', name: 'Memories', help: 'what was kept from earlier chats, and how to keep more' },
    { key: 'tools', name: 'Tools', help: 'the tools the model is offered, and how to use them' },
    { key: 'skills', name: 'Skills', help: 'the skills loaded in the conversation' },
    { key: 'messages', name: 'Messages', help: 'what was written, and the summary of earlier messages' },
    { key: 'files', name: 'Attached files', help: 'the documents and pictures attached' },
    { key: 'results', name: 'Searches and runs', help: 'what searches, pages and code gave back' },
  ]

  interface Row {
    name: string
    help: string
    tokens: number
    color: string
  }

  const counted = $derived(!!turn?.parts && !!turn.parts_counted)

  /** The prompt's parts, adding up to the model's count, and the reply. */
  const rows = $derived.by((): Row[] => {
    if (!turn) return []
    const shown = counted ? countedParts(turn) : guessedParts(turn)
    shown.push({
      name: 'Reply',
      help: 'what the model wrote, its reasoning included',
      tokens: turn.completion_tokens,
      color: 'var(--cx-8)',
    })
    return shown
  })

  /** The parts as the tokenizer counted them, and the rest of the model's count. */
  function countedParts(profiled: ProfiledTurn): Row[] {
    const parts = profiled.parts!
    const prompt = profiled.prompt_tokens
    const total = PARTS.reduce((sum, p) => sum + (parts[p.key] ?? 0), 0)
    // counted apart, the parts can come to a token or two more than counted together
    const scale = total > prompt ? prompt / total : 1
    const shown: Row[] = PARTS.map((p, i) => ({
      name: p.name,
      help: p.help,
      tokens: Math.round((parts[p.key] ?? 0) * scale),
      color: `var(--cx-${i + 1})`,
    }))
    const text = shown.reduce((sum, r) => sum + r.tokens, 0)
    const rest = Math.max(0, prompt - text)
    const pictures = profiled.pictures ?? 0
    const template = {
      name: 'Chat template',
      help: 'the chat template’s own tokens, around the messages and tool calls',
      tokens: rest,
      color: 'var(--ph-other)',
    }
    if (pictures && profiled.text_tokens != null) {
      // the request counted again without its pictures: they are what it lost
      const withoutPictures = Math.min(prompt, profiled.text_tokens)
      shown.find((r) => r.name === 'Attached files')!.tokens += prompt - withoutPictures
      template.tokens = Math.max(0, withoutPictures - text)
    } else if (pictures) {
      template.name = 'Pictures and chat template'
      template.help =
        'the pictures, which the tokenizer doesn’t count, and the chat template’s own tokens'
    }
    shown.push(template)
    return shown
  }

  /** The server's guesses, as shares of the model's count that add up to it. */
  function guessedParts(profiled: ProfiledTurn): Row[] {
    const prompt = profiled.prompt_tokens
    const parts = profiled.parts
    const guessed = parts ? PARTS.reduce((sum, p) => sum + (parts[p.key] ?? 0), 0) : 0
    let left = prompt
    const shown: Row[] = PARTS.map((p, i) => {
      // without the server's guess, it is all messages
      const share = guessed ? (parts![p.key] ?? 0) / guessed : p.key === 'messages' ? 1 : 0
      const last = i === PARTS.length - 1
      const tokens = last ? left : Math.min(left, Math.round(prompt * share))
      left -= tokens
      return { name: p.name, help: p.help, tokens, color: `var(--cx-${i + 1})` }
    })
    // what rounding left over goes to the largest part
    if (left && guessed) shown.reduce((a, b) => (b.tokens > a.tokens ? b : a)).tokens += left
    return shown
  }

  const used = $derived(rows.reduce((sum, r) => sum + r.tokens, 0))
  const usedPct = $derived(Math.min(100, (100 * used) / size))
  const auto = $derived(settings.autoCompact)
  const compactAt = $derived(Math.round(COMPACT_AT * size))
  /** room left before a turn compacts the conversation, or before the context is full */
  const free = $derived(Math.max(0, (auto ? compactAt : size) - used))
  /** with auto-compaction on: what stays free for the replies */
  const kept = $derived(auto ? size - Math.max(compactAt, used) : 0)

  const k = (tokens: number) => (tokens >= 1000 ? `${fmt(tokens / 1000)}k` : String(tokens))
  const pct = (tokens: number) => {
    const share = (100 * tokens) / size
    return `${share > 0 && share < 0.1 ? '<0.1' : share.toFixed(1)}%`
  }
</script>

<div class="card ctxcard">
  <h2 class="h2">Context of the last turn</h2>
  {#if turn}
    <div class="ctxhead">
      <b>{usedPct < 10 ? fmt(usedPct) : Math.round(usedPct)}% used</b>
      <span class="muted">{k(used)} / {k(size)}</span>
    </div>
    <div class="ctxbar" role="img" aria-label="{k(used)} of {k(size)} tokens used">
      {#each rows as row (row.name)}
        {#if row.tokens}
          <i style:width="{(100 * row.tokens) / size}%" style:background={row.color} title="{row.name}: {k(row.tokens)}"
          ></i>
        {/if}
      {/each}
      {#if auto}<span class="ctxbar__mark" style:left="{COMPACT_AT * 100}%"></span>{/if}
    </div>
    {#if auto}
      <div class="ctxmark" style:padding-right="{100 - COMPACT_AT * 100}%">compacts at {COMPACT_AT * 100}%</div>
    {/if}
    <table class="ctxlist">
      <tbody>
        {#each rows as row (row.name)}
          <tr class:is-none={!row.tokens} title={row.help}>
            <td><i class="sq" style:background={row.color}></i>{row.name}</td>
            <td>{k(row.tokens)}</td>
            <td>{pct(row.tokens)}</td>
          </tr>
        {/each}
      </tbody>
      <tbody class="ctxlist__room">
        <tr title={auto ? 'until a turn summarizes the older messages first' : 'until the context is full'}>
          <td><i class="sq sq--free"></i>{auto ? 'Free before compacting' : 'Free space'}</td>
          <td>{k(free)}</td>
          <td>{pct(free)}</td>
        </tr>
        {#if auto}
          <tr title="room auto-compaction keeps for the replies">
            <td><i class="sq sq--kept"></i>Kept for replies</td>
            <td>{k(kept)}</td>
            <td>{pct(kept)}</td>
          </tr>
        {/if}
      </tbody>
    </table>
    <p class="ctxnote">
      {#if counted}
        Counted by the model’s own tokenizer.
      {:else if turn.parts}
        The total is the model’s count; how it splits is estimated from each part’s size.
      {:else}
        The model counted only the total: how this turn split wasn’t recorded.
      {/if}
    </p>
  {:else}
    <p class="sub">No turn yet.</p>
  {/if}
</div>

<style>
  .ctxhead {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    margin: 14px 0 8px;
    font-size: 14px;
  }
  .ctxhead span {
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }
  .ctxbar {
    position: relative;
    display: flex;
    gap: 2px;
    height: 10px;
    border-radius: 999px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .ctxbar i {
    flex: none;
    min-width: 2px;
  }
  .ctxbar__mark {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--ink-muted);
  }
  .ctxmark {
    margin-top: 4px;
    text-align: right;
    font-size: 11px;
    color: var(--ink-muted);
  }
  .ctxlist {
    width: 100%;
    margin-top: 10px;
    border-collapse: collapse;
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }
  .ctxlist td {
    padding: 4px 0;
    white-space: nowrap;
  }
  .ctxlist td + td {
    width: 52px;
    text-align: right;
    color: var(--ink-muted);
  }
  .ctxlist tr.is-none td {
    color: var(--ink-muted);
  }
  .ctxlist__room tr:first-child td {
    border-top: 1px solid var(--line-soft);
    padding-top: 8px;
  }
  .sq {
    display: inline-block;
    width: 10px;
    height: 10px;
    margin-right: 10px;
    border-radius: 2px;
    vertical-align: -1px;
  }
  .sq--free {
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .sq--kept {
    background: var(--line);
  }
  .ctxnote {
    margin: 10px 0 0;
    font-size: 11.5px;
    color: var(--ink-muted);
  }
</style>
