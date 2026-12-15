import { getPicture, getPreview, getThumbnail } from './store-api'

/** Loads a guarded attachment for an img element, as it is, and releases its browser URL with the
 * element: for a picture shown large. */
export const storedImage = (node: HTMLImageElement, initial: string | undefined) =>
  showStored(node, initial, getPicture)

/** As `storedImage`, the picture's preview: for a picture shown a few hundred pixels wide. */
export const storedPreview = (node: HTMLImageElement, initial: string | undefined) =>
  showStored(node, initial, getPreview)

/** As `storedImage`, the picture's thumbnail: for a tile or a row of the Files page. */
export const storedThumbnail = (node: HTMLImageElement, initial: string | undefined) =>
  showStored(node, initial, getThumbnail)

function showStored(
  node: HTMLImageElement,
  initial: string | undefined,
  get: (hash: string, signal: AbortSignal) => Promise<Blob>,
) {
  let dispose: (() => void) | undefined
  function update(hash: string | undefined) {
    dispose?.()
    node.removeAttribute('src')
    node.dataset.attachment = hash ?? ''
    node.removeAttribute('title')
    if (!hash) return
    const controller = new AbortController()
    let url: string | undefined
    dispose = () => {
      controller.abort()
      if (url) URL.revokeObjectURL(url)
    }
    void get(hash, controller.signal)
      .then((picture) => {
        if (controller.signal.aborted) return
        url = URL.createObjectURL(picture)
        node.src = url
      })
      .catch(() => {
        if (!controller.signal.aborted) node.title = 'Picture unavailable'
      })
  }
  update(initial)
  return { update, destroy: () => dispose?.() }
}
