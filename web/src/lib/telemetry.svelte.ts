// Settings' "Telemetry": where the server sends its traces, logs and metrics, if anywhere. They
// are set in its config file and read as it starts, so the page shows them and says when the
// file has changed since, which a restart applies.
import * as monitorApi from './monitor-api'
import type { TelemetryStatus } from './server-types'
import { errorMessage } from './util'

export const telemetry = $state({
  /** null until the server answers */
  status: null as TelemetryStatus | null,
  /** why the last load failed */
  error: '',
})

export async function loadTelemetry() {
  try {
    telemetry.status = await monitorApi.telemetryStatus()
    telemetry.error = ''
  } catch (e) {
    telemetry.error = errorMessage(e)
  }
}

/** How telemetry stands, in words. */
export function telemetryText(status: TelemetryStatus): string {
  if (status.error) return "The file's settings can't be used"
  if (!status.sending) return 'Off'
  return `Sending to ${status.settings.address ?? 'the stores'}`
}
