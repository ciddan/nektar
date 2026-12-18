<script lang="ts">
  // Settings' "Disk use": how much Nektar keeps on disk, by kind, and how much each chat does,
  // the largest first. The folders' sizes are as the server last measured them, at most ten
  // minutes ago; "Measure again" has it walk them now. A chat in the list opens it; one in the
  // bin is marked so, and isn't opened.
  import { openConv } from './convs.svelte'
  import { diskParts, measuredAgo } from './disk-use'
  import { diskUse, loadDiskUse } from './disk-use.svelte'
  import { go } from './router.svelte'
  import { byteSize, nf } from './util'

  /** the chats listed before "Show more" */
  const FIRST = 20

  let all = $state(false)
  let now = $state(Date.now())
  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 30_000)
    return () => clearInterval(timer)
  })

  const shown = $derived(diskUse.shown)
  const parts = $derived(shown ? diskParts(shown.parts) : [])
  const chats = $derived(shown ? (all ? shown.chats : shown.chats.slice(0, FIRST)) : [])
  const more = $derived(shown ? shown.chats.length - chats.length : 0)

  /** a size, or a dash for none */
  const size = (n: number) => (n ? byteSize(n) : '–')

  function open(id: string) {
    void openConv(id)
    go('chat')
  }
</script>

<div class="card form" id="disk-use">
  <div class="row head">
    <h2 class="h2">Disk use</h2>
    <span class="sub measured">
      {#if diskUse.measuring}
        Measuring…
      {:else if shown}
        Measured {measuredAgo(shown.measured, now)}
      {/if}
    </span>
    <button class="sbtn" disabled={diskUse.measuring} onclick={() => loadDiskUse(true)}>Measure again</button>
  </div>
  {#if diskUse.error}<p class="serve-problem">{diskUse.error}</p>{/if}

  {#if shown}
    <p class="total">
      <b>{byteSize(shown.total)}</b> <span class="sub">in {shown.folder}</span>
    </p>
    <div class="bar" role="img" aria-label="Disk use by kind">
      {#each parts as part (part.key)}
        {#if part.share > 0}
          <i style:width="{part.share * 100}%" style:background={part.color} title="{part.label}: {byteSize(part.bytes)}"></i>
        {/if}
      {/each}
    </div>
    <ul class="legend">
      {#each parts as part (part.key)}
        <li data-part={part.key}>
          <span><i style:background={part.color}></i>{part.label}</span>
          <b>{size(part.bytes)}</b>
        </li>
      {/each}
    </ul>

    <h3 class="part">
      Chats <small class="sub">largest first · {nf(shown.chats.length)} {shown.chats.length === 1 ? 'chat' : 'chats'}</small>
    </h3>
    {#if shown.chats.length === 0}
      <p class="sub" style="margin:0">No chats yet.</p>
    {:else}
      <table class="chats">
        <thead>
          <tr>
            <th scope="col">Chat</th>
            <th scope="col" class="n wide">Messages</th>
            <th scope="col" class="n wide">Files</th>
            <th scope="col" class="n wide">Repos</th>
            <th scope="col" class="n wide">Code</th>
            <th scope="col" class="n">Total</th>
          </tr>
        </thead>
        <tbody>
          {#each chats as chat (chat.id)}
            <tr>
              <th scope="row">
                {#if chat.binned}
                  <span class="title">{chat.title || 'Untitled'}</span> <small class="sub">in the bin</small>
                {:else}
                  <button class="link title" onclick={() => open(chat.id)}>{chat.title || 'Untitled'}</button>
                {/if}
              </th>
              <td class="n wide">{size(chat.messages)}</td>
              <td class="n wide">{size(chat.files)}</td>
              <td class="n wide">{size(chat.repos)}</td>
              <td class="n wide">{size(chat.code)}</td>
              <td class="n"><b>{size(chat.total)}</b></td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if more > 0}
        <button class="sbtn" onclick={() => (all = true)}>Show {nf(more)} more</button>
      {/if}
    {/if}
    <small class="sub">
      Messages are the text of every branch, with the draft. A file attached in two chats counts in each, and once in
      the total; so do a forked chat's repositories and scratch files. Code is the chat's installed packages and its
      scratch folder. A chat in the bin keeps all of it until the bin is emptied.
    </small>
  {:else if !diskUse.error}
    <p class="sub" style="margin:0">Measuring…</p>
  {/if}
</div>

<style>
  .head {
    align-items: baseline;
    gap: 8px 14px;
  }
  .head .h2 {
    margin-right: auto;
  }
  .measured {
    font-size: 13px;
  }
  .total {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .total b {
    font-size: 22px;
    font-weight: 600;
  }
  .bar {
    display: flex;
    height: 12px;
    overflow: hidden;
    border-radius: 6px;
    background: var(--line-soft);
  }
  .bar i {
    min-width: 2px;
  }
  .legend {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 4px 24px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 13px;
  }
  .legend li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }
  .legend i {
    display: inline-block;
    width: 10px;
    height: 10px;
    margin-right: 8px;
    border-radius: 2px;
  }
  .legend b,
  .n {
    font-variant-numeric: tabular-nums;
    font-weight: 500;
  }
  .chats {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  .chats th,
  .chats td {
    padding: 7px 4px;
    border-bottom: 1px solid var(--line-soft);
    text-align: left;
    font-weight: 400;
  }
  .chats thead th {
    color: var(--ink-muted);
    font-size: 12px;
  }
  .chats .n {
    text-align: right;
    white-space: nowrap;
    color: var(--ink-soft);
  }
  .chats td.n b {
    color: var(--ink);
  }
  .title {
    overflow-wrap: anywhere;
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .link:hover {
    text-decoration: underline;
  }
  @media (max-width: 560px) {
    .chats .wide {
      display: none;
    }
  }
</style>
