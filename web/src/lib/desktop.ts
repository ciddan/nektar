// Files from other apps, in the desktop app. WebKitGTK gives the page only the addresses of
// files dropped from the file manager or copied there, not the files, so the app takes them
// and offers them here (src-tauri/src/files.rs). In a browser none of this is needed: the
// page's own drop and paste handlers get the files.
import { invoke, isTauri } from '@tauri-apps/api/core'

/** a file the app offers, before the page takes it */
interface Offered {
  id: number
  name: string
  /** a picture's MIME type; '' for anything else */
  type: string
}

export const inApp = isTauri()

const take = (offered: Offered[]): Promise<File[]> =>
  Promise.all(
    offered.map(async ({ id, name, type }) => {
      const data = await invoke<ArrayBuffer>('take_file', { id })
      return new File([data], name, { type })
    }),
  )

/** Hands files dropped on the window to `add`, from now until the returned function is
 * called. */
export function onDroppedFiles(add: (files: File[]) => void, fail: (why: string) => void) {
  const dropped = (e: Event) => {
    take((e as CustomEvent<Offered[]>).detail).then(add, (why) => fail(String(why)))
  }
  addEventListener('nektar:files', dropped)
  return () => removeEventListener('nektar:files', dropped)
}

/** A paste that names files (copied in the file manager or an image viewer) but carries none:
 * WebKitGTK keeps their addresses from the page, so the address list reads as empty. */
export const pastesFileAddresses = (data: DataTransfer) =>
  inApp && data.types.includes('text/uri-list') && data.getData('text/uri-list') === ''

/** The files on the clipboard, which the app reads. */
export async function pastedFiles(): Promise<File[]> {
  return take(await invoke<Offered[]>('pasted_files'))
}
