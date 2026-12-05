<script lang="ts">
  // A first Monitor: the recent turns as FLM reported them. The full Monitor and Profiling
  // pages (live state, charts, phases) come over from the old page next.
  import { onMount } from 'svelte'
  import * as api from '../lib/api'
  import { fmt, nf, pretty } from '../lib/util'

  let turns: api.Turn[] = $state([])
  let error = $state('')

  async function load() {
    try {
      turns = (await api.profile()).toReversed()
      error = ''
    } catch (e) {
      error = e instanceof Error ? e.message : String(e)
    }
  }

  onMount(() => {
    load()
    const timer = setInterval(load, 4000)
    return () => clearInterval(timer)
  })
</script>

<div class="page__body">
  <div class="wrap">
    <div class="card">
      <div class="row" style="margin-bottom:6px"><h2 class="h2">Recent turns</h2></div>
      {#if error}<p class="sub">{error}</p>{/if}
      <div class="tablewrap">
        <table class="table">
          <thead>
            <tr>
              <th>Model</th>
              <th class="num">Prompt</th>
              <th class="num">Cached</th>
              <th class="num">Output</th>
              <th class="num">Prompt tok/s</th>
              <th class="num">Write tok/s</th>
              <th class="num">Time</th>
            </tr>
          </thead>
          <tbody>
            {#each turns as t (t.at)}
              <tr>
                <td>{pretty(t.model)}</td>
                <td class="num">{nf(t.prompt_tokens)}</td>
                <td class="num">{nf(t.cached_tokens)}</td>
                <td class="num">{nf(t.completion_tokens)}</td>
                <td class="num">{fmt(t.prefill_tps)}</td>
                <td class="num">{fmt(t.decode_tps)}</td>
                <td class="num">{fmt(t.wall_s)} s</td>
              </tr>
            {:else}
              <tr><td colspan="7" class="muted">No turns yet.</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    </div>
  </div>
</div>
