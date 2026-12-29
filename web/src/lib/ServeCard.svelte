<script lang="ts">
  // The card in Settings of a server that Nektar runs, or uses as it is: whether it answers, a
  // button that starts it again, what Nektar does with it, why it stopped, and what is wrong with
  // its settings. The settings themselves are each server's own, and follow.
  import type { Snippet } from 'svelte'
  import { owns } from './runners'
  import type { ServeState } from './server-types'

  interface Props {
    id: string
    title: string
    /** the server's own name, as its button has it: "Restart llama-server" */
    name: string
    /** how it is, as the server has it */
    serve: { state?: ServeState; error?: string | null; settings_error?: string | null }
    /** the same in words, and whether it can be used */
    stands: string
    answers: boolean
    /** Nektar can start it, and start it again */
    startable: boolean
    /** a start, or a save, is under way */
    busy: boolean
    onstart: () => void
    /** what Nektar does with it, as it is now */
    note: string
    /** where its log is, when that is worth saying */
    log?: string
    /** why a save or a start didn't work */
    problem?: string | null
    children: Snippet
  }

  let {
    id,
    title,
    name,
    serve,
    stands,
    answers,
    startable,
    busy,
    onstart,
    note,
    log,
    problem,
    children,
  }: Props = $props()
</script>

<div class="card form" {id}>
  <h2 class="h2">{title}</h2>
  <div class="row">
    <span class="status" data-ok={String(answers)}><i></i>{stands}</span>
    {#if startable}
      <button class="sbtn" onclick={onstart} disabled={busy || serve.state === 'starting'}
        >{owns(serve.state) ? 'Restart' : 'Start'} {name}</button
      >
    {/if}
  </div>
  {#if note}<p class="sub said">{note}</p>{/if}
  {#if serve.state === 'failed' && serve.error}
    <pre class="serve-error">{serve.error}</pre>
  {/if}
  {#if log}<p class="sub said">{log}</p>{/if}
  {#if problem}<p class="serve-problem">{problem}</p>{/if}
  {#if serve.settings_error}
    <p class="serve-problem">{serve.settings_error}. Nektar uses the defaults until it's fixed.</p>
  {/if}
  {@render children()}
</div>

<style>
  .said {
    margin: 0;
  }
</style>
