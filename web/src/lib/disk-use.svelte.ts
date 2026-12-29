// Settings' "Disk use", as the server last measured it (store-api's getDiskUse). Settings loads
// it as it opens, for its tile; the card can ask the server to measure the folders again.
import type { DiskUse } from './server-types'
import * as store from './store-api'
import { errorMessage } from './util'

export const diskUse = $state({
  /** null until the server answers */
  shown: null as DiskUse | null,
  /** the server is measuring, as the user asked */
  measuring: false,
  /** why the last load failed */
  error: '',
})

export async function loadDiskUse(again = false) {
  diskUse.measuring = again
  try {
    diskUse.shown = await store.getDiskUse(again)
    diskUse.error = ''
  } catch (e) {
    diskUse.error = errorMessage(e)
  } finally {
    diskUse.measuring = false
  }
}
