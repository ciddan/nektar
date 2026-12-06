import { getPicture } from './store-api'

/** Loads a guarded attachment for an img element and releases its browser URL with the element. */
export function storedImage(node: HTMLImageElement, initial: string | undefined) {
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
    void getPicture(hash, controller.signal)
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
