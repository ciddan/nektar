// Where in a text box a character is drawn, for what opens beside the caret (the message box's
// pickers). A text box doesn't say: a copy of it, hidden, holds the text up to the character,
// laid out as the box lays it out, and a mark after it says where it ends up.

/** The styles that decide where a text box's text goes. */
const LAYOUT = [
  'boxSizing',
  'width',
  'paddingTop',
  'paddingRight',
  'paddingBottom',
  'paddingLeft',
  'borderTopWidth',
  'borderRightWidth',
  'borderBottomWidth',
  'borderLeftWidth',
  'fontFamily',
  'fontSize',
  'fontWeight',
  'fontStyle',
  'letterSpacing',
  'lineHeight',
  'textTransform',
  'wordSpacing',
  'tabSize',
  'textIndent',
] as const

/** Where the character at `index` of the box's text starts, from the box's top left corner,
 * as it shows now (scrolled). */
export function caretOffset(
  box: HTMLTextAreaElement,
  index: number,
): { left: number; top: number } {
  const copy = document.createElement('div')
  const style = getComputedStyle(box)
  for (const name of LAYOUT) copy.style[name] = style[name]
  Object.assign(copy.style, {
    position: 'absolute',
    top: '0',
    left: '0',
    visibility: 'hidden',
    whiteSpace: 'pre-wrap',
    overflowWrap: 'break-word',
    overflow: 'hidden',
  })
  copy.textContent = box.value.slice(0, index)
  const mark = document.createElement('span')
  mark.textContent = '​'
  copy.append(mark)
  document.body.append(copy)
  const offset = { left: mark.offsetLeft - box.scrollLeft, top: mark.offsetTop - box.scrollTop }
  copy.remove()
  return offset
}
