<script lang="ts">
  // Settings' "Telemetry": where the server sends its traces, logs and metrics, and the caps on
  // what waits to go. Set in the server's config file, not here: the server reads them as it
  // starts, so a change takes a restart.
  import { telemetry, telemetryText } from './telemetry.svelte'
  import { nf } from './util'

  const status = $derived(telemetry.status)
  const settings = $derived(status?.settings)
</script>

<div class="card form" id="telemetry">
  <h2 class="h2">Telemetry</h2>
  <p class="sub" style="margin:0">
    The server can send its traces, logs and metrics to Grafana's stores on the LAN: ids, names, counts and times,
    never what a chat says. They're set in the <code>[telemetry]</code> table of its config file{#if status?.file}, <code
        >{status.file}</code
      >{/if}, and read as it starts: a change takes a restart.
  </p>
  {#if telemetry.error}<p class="serve-problem">{telemetry.error}</p>{/if}

  {#if status && settings}
    <div class="row">
      <span class="status" data-ok={String(status.sending)}><i></i>{telemetryText(status)}</span>
    </div>
    {#if status.error}<p class="serve-problem">{status.error}</p>{/if}
    {#if status.changed}
      <p class="serve-problem">The file says otherwise now: restart Nektar to apply it.</p>
    {/if}
    <div class="kv">
      {#if status.sending}
        <div><span>Traces</span><b>{status.traces}</b></div>
        <div><span>Metrics</span><b>{status.metrics}</b></div>
        <div><span>Logs</span><b>{status.logs}</b></div>
      {/if}
      <div><span>Spans waiting, at most</span><b>{nf(settings.span_queue)}</b></div>
      <div><span>Log records waiting, at most</span><b>{nf(settings.log_queue)}</b></div>
      <div><span>An export's time, at most</span><b>{settings.export_timeout_s} s</b></div>
      <div><span>Metrics sent every</span><b>{settings.metric_interval_s} s</b></div>
      <div><span>Traces kept</span><b>{settings.sampling_percent}%</b></div>
    </div>
    <small class="sub">
      When the stores can't be reached, what would go is dropped rather than waited for. See
      docs/observability.md for what is sent, and how to run the stores.
    </small>
  {/if}
</div>
