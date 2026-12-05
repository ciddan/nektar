// The side panel that shows a web page from a reply: the page itself, run in a sandbox, or its code.

export const preview = $state({
  open: false,
  /** the page's HTML */
  html: '',
  /** its name in the panel's tab, e.g. page.html */
  name: '',
  tab: 'page' as 'page' | 'code',
  /** bumped to run the page again from the start */
  runs: 0,
})

export function openPreview(html: string, name: string) {
  preview.html = html
  preview.name = name
  preview.tab = 'page'
  preview.runs++
  preview.open = true
}

export function closePreview() {
  preview.open = false
}
