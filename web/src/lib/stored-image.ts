import { previewPath, thumbnailPath } from './store-api'

/** Shows a stored picture's preview in an img element, from its address on the server: for a
 * picture in the chat. */
export const storedPreview = (node: HTMLImageElement, hash: string | undefined) =>
  showStored(node, hash, previewPath)

/** As `storedPreview`, the picture's thumbnail: for a tile or a row of the Files page. */
export const storedThumbnail = (node: HTMLImageElement, hash: string | undefined) =>
  showStored(node, hash, thumbnailPath)

export function showStored(
  node: HTMLImageElement,
  initial: string | undefined,
  pathOf: (hash: string) => string,
) {
  function update(hash: string | undefined) {
    // the picture before goes at once, rather than stay until this one has loaded
    node.removeAttribute('src')
    node.dataset.attachment = hash ?? ''
    node.removeAttribute('title')
    if (hash) node.src = pathOf(hash)
  }
  // no broken picture in its place: what it is, in words
  function failed() {
    node.removeAttribute('src')
    node.title = 'Picture unavailable'
  }
  node.addEventListener('error', failed)
  update(initial)
  return { update, destroy: () => node.removeEventListener('error', failed) }
}
