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
    <dl class="settings">
      {#if status.sending}
        <dt>Traces</dt>
        <dd><code>{status.traces}</code></dd>
        <dt>Metrics</dt>
        <dd><code>{status.metrics}</code></dd>
        <dt>Logs</dt>
        <dd><code>{status.logs}</code></dd>
      {/if}
      <dt>Spans waiting, at most</dt>
      <dd>{nf(settings.span_queue)}</dd>
      <dt>Log records waiting, at most</dt>
      <dd>{nf(settings.log_queue)}</dd>
      <dt>An export's time, at most</dt>
      <dd>{settings.export_timeout_s} s</dd>
      <dt>Metrics sent every</dt>
      <dd>{settings.metric_interval_s} s</dd>
      <dt>Traces kept</dt>
      <dd>{settings.sampling_percent}%</dd>
    </dl>
    <small class="sub">
      When the stores can't be reached, what would go is dropped rather than waited for. See
      docs/observability.md for what is sent, and how to run the stores.
    </small>
  {/if}
</div>

<style>
  /* the settings as label and value, one pair a line; the URLs may wrap anywhere */
  .settings {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 8px 20px;
    margin: 0;
    font-size: 13px;
  }
  dt {
    color: var(--ink-muted);
  }
  dd {
    margin: 0;
    color: var(--ink);
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  dd code {
    font-size: 12px;
    font-weight: 400;
  }
  @media (max-width: 520px) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }
    dd + dt {
      margin-top: 8px;
    }
  }
</style>
