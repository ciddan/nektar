// What markdown.ts writes is put into the page as HTML ({@html}), so what a model or a web page
// can make it write is the page's defence against script injection. These tests read its output
// as a browser would (parse5 follows the HTML standard's parsing) and check that it holds nothing
// but the elements and attributes the renderer writes itself.
import { parseFragment, type DefaultTreeAdapterTypes } from 'parse5'
import { describe, expect, test } from 'vitest'
import { highlight } from './highlight'
import { codeBlocks, isHtmlPage, renderMarkdown, segments, type Source } from './markdown'

/** What a message shows of `text` as HTML: the Markdown between its code blocks, which
 * Markdown.svelte draws as CodeBlocks. */
const prose = (text: string, sources: Source[] | null = null) =>
  segments(text, sources)
    .map((seg) => (seg.kind === 'prose' ? seg.html : ''))
    .join('')

/** The same on one line, as the tests below spell it. */
const mdBlock = (text: string, sources: Source[] | null = null) =>
  prose(text, sources).replaceAll('\n', '')

/** All the HTML the page makes of `text`: a message's prose, and a reasoning's whole text, its
 * code blocks drawn too. */
const written = (text: string, sources: Source[] | null = null) =>
  prose(text, sources) + renderMarkdown(text)

type Node = DefaultTreeAdapterTypes.ChildNode
type Element = DefaultTreeAdapterTypes.Element

const MATHML = 'http://www.w3.org/1998/Math/MathML'

/** The elements markdown.ts writes, each with the attributes it may carry. */
const HTML_ELEMENTS: Record<string, string[]> = {
  p: [],
  br: [],
  hr: [],
  strong: [],
  em: [],
  s: [],
  blockquote: [],
  code: ['class'],
  pre: [],
  a: ['href', 'target', 'rel', 'class', 'title'],
  ul: [],
  ol: ['start'],
  li: [],
  h3: ['class'],
  h4: ['class'],
  h5: ['class'],
  h6: ['class'],
  div: ['class'],
  table: ['class'],
  thead: [],
  tbody: [],
  tr: [],
  // a column's alignment
  th: ['style'],
  td: ['style'],
  // a displayed formula's wrapper, a code block's language, and highlighted code's tokens
  span: ['class'],
}

/** The elements math.js writes. */
const MATH_ELEMENTS = new Set(
  (
    'math semantics annotation mrow mi mn mo mtext mspace mstyle mover munder munderover ' +
    'mphantom mpadded mfrac mtable mtr mtd msup msub msubsup msqrt mroot'
  ).split(' '),
)

/** And their attributes: presentation only, none that names an address or a handler. */
const MATH_ATTRIBUTES = new Set(
  (
    'display encoding style stretchy fence form lspace rspace width height depth minsize ' +
    'maxsize scriptlevel displaystyle mathvariant movablelimits largeop accent linethickness ' +
    'mathcolor mathbackground class'
  ).split(' '),
)

const CLASSES = new Set([
  'inl',
  'cite',
  'mdh',
  'tablewrap',
  'table mdtable',
  'codeblock',
  'codehead',
  'mathblock',
  'mathunk',
])
/** A highlighted token's class, as highlight.js writes it: "hljs-title function_", and
 * "language-javascript" around a language inside another. */
const TOKEN_CLASS = /^(hljs-[a-z_-]+( [a-z_-]+_)*|language-[a-z0-9_-]+)$/

/** What is wrong with one element, if anything. */
function fault(element: Element): string | null {
  const { tagName, namespaceURI, attrs } = element
  const inMath = namespaceURI === MATHML
  const allowed = inMath
    ? MATH_ELEMENTS.has(tagName) && MATH_ATTRIBUTES
    : HTML_ELEMENTS[tagName] && new Set(HTML_ELEMENTS[tagName])
  if (!allowed) return `<${tagName}> is not an element the renderer writes`
  for (const { name, value } of attrs) {
    if (!allowed.has(name)) return `<${tagName} ${name}> is not an attribute the renderer writes`
    if (name === 'href' && value !== '#' && !/^(https?:|mailto:)/i.test(value))
      return `a link to ${value}`
    if (name === 'class' && !CLASSES.has(value) && !(tagName === 'span' && TOKEN_CLASS.test(value)))
      return `class="${value}"`
    if (!inMath && name === 'style' && !/^text-align:(left|right|center)$/.test(value))
      return `style="${value}"`
    if (name === 'target' && value !== '_blank') return `target="${value}"`
    if (name === 'rel' && value !== 'noopener') return `rel="${value}"`
    if (name === 'start' && !/^\d{1,9}$/.test(value)) return `start="${value}"`
    // a formula's own attributes: numbers, lengths, names and the styles math.js writes; a
    // style that loads something would be an address
    if (inMath && name !== 'encoding') {
      if (!/^[\w #%.,:;()+-]*$/.test(value) || /url|expression|import|javascript/i.test(value))
        return `<${tagName} ${name}="${value}">`
    }
  }
  return null
}

/** Every fault in `html`, read as a browser reads it. */
function faults(html: string): string[] {
  const found: string[] = []
  const walk = (nodes: Node[]) => {
    for (const node of nodes) {
      if (!('tagName' in node)) continue
      const wrong = fault(node)
      if (wrong) found.push(wrong)
      walk(node.childNodes)
    }
  }
  walk(parseFragment(html).childNodes)
  return found
}

/** The text of `html`, as a reader sees it. */
function shown(html: string): string {
  const read = (nodes: Node[]): string =>
    nodes
      .map((node) =>
        'value' in node ? node.value : 'childNodes' in node ? read(node.childNodes) : '',
      )
      .join('')
  return read(parseFragment(html).childNodes)
}

describe('the checker itself', () => {
  test.each([
    ['<img src=x onerror=alert(1)>', '<img>'],
    ['<p onclick="x()">a</p>', '<p onclick>'],
    ['<a href="javascript:alert(1)">a</a>', 'a link to javascript:alert(1)'],
    ['<a href=" data:text/html,x">a</a>', 'a link to'],
    ['<math><mi href="https://example.com">x</mi></math>', '<mi href>'],
    ['<math><mtext><img src=x></mtext></math>', '<img>'],
    ['<math><mrow style="background:url(https://example.com/x)">x</mrow></math>', '<mrow style='],
    ['<math><annotation-xml encoding="text/html"><p>x</p></annotation-xml></math>', 'annotation'],
    ['<svg><script>alert(1)</script></svg>', '<svg>'],
    ['<code class="evil">a</code>', 'class="evil"'],
    ['<code class="hljs-keyword">a</code>', 'class="hljs-keyword"'],
    ['<span class="hljs-keyword evil">a</span>', 'class="hljs-keyword evil"'],
    ['<td style="background:url(https://example.com/x)">a</td>', 'style="background'],
    ['<img src="https://example.com/x.png">', '<img>'],
  ])('finds what is wrong with %s', (html, wrong) => {
    expect(faults(html).join('\n')).toContain(wrong)
  })

  test('passes what the renderer writes', () => {
    expect(
      faults('<p>a <a href="https://example.com" target="_blank" rel="noopener">b</a></p>'),
    ).toEqual([])
    expect(faults('<math display="block"><mrow><mi>x</mi></mrow></math>')).toEqual([])
    expect(
      faults('<span class="hljs-title function_">a</span><td style="text-align:right">1</td>'),
    ).toEqual([])
  })
})

/** Text that tries to become markup: in prose, in each markdown construct, and in formulas. */
const HOSTILE = [
  '<img src=x onerror=alert(1)>',
  '<script>alert(1)</script>',
  '</p><script>alert(1)</script><p>',
  '<svg onload=alert(1)>',
  '<a href="javascript:alert(1)">click</a>',
  '&lt;img src=x onerror=alert(1)&gt; &#60;script&#62; &amp;lt;b&amp;gt;',
  '# <img src=x onerror=alert(1)>',
  '- <img src=x onerror=alert(1)>',
  '1. <img src=x onerror=alert(1)>',
  '9" onmouseover="alert(1)) item',
  '| <img src=x onerror=alert(1)> | b |\n|---|---|\n| <script>alert(1)</script> | d |',
  '`<img src=x onerror=alert(1)>`',
  '**<img src=x onerror=alert(1)>** and *<svg onload=alert(1)>*',
  '> <img src=x onerror=alert(1)>',
  '~~<img src=x onerror=alert(1)>~~',
  '&#x3C;script&#x3E;alert(1)&#x3C;/script&#x3E;',
  '| a | b |\n|:-:|--:|\n| <svg onload=alert(1)> | d |',
  // pictures aren't fetched: one is a link to it, if its address is one
  '![x](https://example.com/x.png)',
  '![x](javascript:alert(1))',
  '![<img src=x onerror=alert(1)>](https://example.com/x.png "\\"><script>alert(1)</script>")',
  // code blocks: the language is a fence's own text, and so is the code
  '```"><img src=x onerror=alert(1)>\n<script>alert(1)</script>\n```',
  '```html\n</code></pre><script>alert(1)</script>\n```',
  '- a\n  ```js"onmouseover="alert(1)\n  </code><img src=x onerror=alert(1)>\n  ```',
  '> ```<script>\n> <svg onload=alert(1)>',
  '~~~html onclick=alert(1)\n<img src=x onerror=alert(1)>',
  // links: only http, https and mailto, and nothing in the address ends the attribute
  '<javascript:alert(1)>',
  '<https://example.com/"onmouseover="alert(1)>',
  'https://example.com/"><img src=x onerror=alert(1)>',
  'mailto:a@example.com"><img src=x onerror=alert(1)>',
  '[a][b]\n\n[b]: javascript:alert(1)',
  '[a][b]\n\n[b]: https://example.com/ "\\"><img src=x onerror=alert(1)>"',
  '[click](https://example.com "\\" onmouseover=\\"alert(1)")',
  "[click](https://example.com '\"><script>alert(1)</script>')",
  '[click](javascript:alert(1))',
  '[click](JaVaScRiPt:alert(1))',
  '[click](data:text/html,<script>alert(1)</script>)',
  '[click](vbscript:msgbox(1))',
  '[click](https://example.com/"onmouseover="alert(1))',
  "[click](https://example.com/'onmouseover='alert(1))",
  '[click](https://example.com/"><img src=x onerror=alert(1)>)',
  '[click](https://example.com/`x`)',
  '[click](https://example.com/**x**)',
  '[click](https://example.com/*x*)',
  '[<img src=x onerror=alert(1)>](https://example.com)',
  '["onmouseover="alert(1)](https://example.com)',
  '[a](https://example.com) [b](javascript:alert(1)) [c](https://example.com)',
  // formulas: an attribute is never taken from the text but for a colour that passes a pattern
  '$<img src=x onerror=alert(1)>$',
  '$\\text{<img src=x onerror=alert(1)>}$',
  '$\\text{</mtext></math><script>alert(1)</script>}$',
  '$\\mathrm{<script>alert(1)</script>}$',
  '$\\color{red" onclick="alert(1)}x$',
  '$\\color{red}x$ and ${\\color{#f00" onclick="alert(1)} x}$',
  '$\\textcolor{red" onmouseover="alert(1)}{x}$',
  '$\\textcolor{expression(alert(1))}{x}$',
  '$\\colorbox{red;background:url(javascript:alert(1))}{x}$',
  '$\\colorbox{url(https://example.com/x)}{x}$',
  '$\\href{javascript:alert(1)}{x}$',
  '$\\url{javascript:alert(1)}$',
  '$\\class{evil}{x}$ $\\style{background:url(x)}{x}$ $\\cssId{a}{x}$ $\\htmlData{a=b}{x}$',
  '$\\unicode{<script>}$ $\\char"3C script\\char"3E$',
  '$\\hspace{1em" onmouseover="alert(1)}x$',
  '$\\rule{1em" onmouseover="alert(1)}{1em}$',
  '$\\begin{array}{l" onload="alert(1)} a & b \\end{array}$',
  '$\\begin{array}{|c|"><script>alert(1)</script>} a \\end{array}$',
  '$\\begin{evil"><script>alert(1)</script>} a \\end{evil}$',
  '$\\left<img src=x onerror=alert(1)\\right>$',
  '$\\operatorname{<script>alert(1)</script>}$',
  '$\\xrightarrow[<img src=x onerror=alert(1)>]{<svg onload=alert(1)>}$',
  '$a < b > c & d " e \' f$',
  '$$<script>alert(1)</script>$$',
  '\\[ \\frac{<img src=x onerror=alert(1)>}{2} \\]',
  '\\( x \\) \\begin{align} a &= "<script>alert(1)</script>" \\end{align}',
  // formulas that don't close, or don't read: they stay text
  '$\\frac{1}{$',
  '$x^{$ and $}$',
  '$\\left( x$',
  '$\\begin{matrix} a & b$',
  '$\\undefinedcommand{<script>alert(1)</script>}$',
  '$' + '{'.repeat(300) + 'x' + '}'.repeat(300) + '$',
  '[click](https://example.com/) $x" onclick="alert(1)$',
  '[$x$](https://example.com/$y$)',
  '`$x$` and $`<img src=x onerror=alert(1)>`$',
]

/** Sources as a search could bring them: an address or a title is a web page's own. */
const SOURCES: Source[] = [
  { url: 'javascript:alert(1)', title: '"><img src=x onerror=alert(1)>' },
  { url: 'https://example.com/"onmouseover="alert(1)', title: "' onmouseover='alert(1)" },
  { url: 'data:text/html,<script>alert(1)</script>' },
]

describe('what markdown.ts writes holds only what the renderer writes', () => {
  test.each(HOSTILE)('%j', (text) => {
    expect(faults(written(text))).toEqual([])
    expect(faults(written(text + ' [1] [2, 3] [1,2]', SOURCES))).toEqual([])
  })

  test('at every point of a reply as it is written', () => {
    for (const text of HOSTILE) {
      for (let end = 1; end < text.length; end++) {
        const part = text.slice(0, end)
        expect(faults(written(part, SOURCES)), JSON.stringify(part)).toEqual([])
      }
    }
  })

  test('however the pieces are put together', () => {
    const pieces = [
      '<>"\'&`*_[]()$\\{}|#-!\n '.split(''),
      ['\n\n', '](', 'https://example.com/', 'javascript:', '$$', '\\(', '\\)', '\\[', '\\]'],
      ['\\color{', '\\text{', '\\begin{array}{', '\\end{array}', '\\frac', '\\left', '\\right'],
      ['<script>', '<img src=x onerror=alert(1)>', ' onclick="alert(1)"', '\u0002', '0\u0003'],
      [
        'x',
        '1',
        '1. ',
        '- ',
        '# ',
        '| a | b |',
        '[1]',
        '**',
        'red',
        '> ',
        '~~',
        '![',
        '```',
        '~~~',
      ],
      ['|---|:-:|', '[b]: ', 'mailto:', '<https://example.com/', '&#x3C;', '    ', '\n```html\n'],
    ].flat()
    // the same pieces each run: a failure can be run again
    let seed = 20261211
    const next = (below: number) => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
      return seed % below
    }
    for (let run = 0; run < 3000; run++) {
      const text = Array.from({ length: 2 + next(14) }, () => pieces[next(pieces.length)]).join('')
      expect(faults(written(text, SOURCES)), JSON.stringify(text)).toEqual([])
    }
  })

  test('and the hostile text is shown as text', () => {
    const text = '<img src=x onerror=alert(1)> & "quotes" \'too\''
    expect(shown(mdBlock(text))).toBe(text)
    expect(shown(mdBlock('`<b>` and [<i>](https://example.com)'))).toBe('<b> and <i>')
    // and code is shown as code, under its language
    expect(shown(renderMarkdown('```html\n<script>alert(1)</script>\n```'))).toBe(
      'html<script>alert(1)</script>\n\n',
    )
  })

  test('highlighted code is the code, in spans', () => {
    const code = [
      ['html', '<img src=x onerror=alert(1)><script>alert("</script>")</script>'],
      ['js', 'const a = "</code><img src=x onerror=alert(1)>" // <script>alert(1)</script>'],
      ['markdown', '# <svg onload=alert(1)>\n[a](javascript:alert(1)) <b onclick="x()">'],
      ['bash', 'echo "<img src=x onerror=alert(1)>" && cat <<EOF\n</span><script>\nEOF'],
      ['svelte', '<script>alert(1)</script>{@html "<img src=x onerror=alert(1)>"}'],
    ] as const
    for (const [lang, text] of code) {
      const html = highlight(text, lang)
      expect(html, lang).not.toBeNull()
      expect(html, lang).toContain('<span class="hljs-')
      expect(faults(`<pre><code>${html}</code></pre>`), lang).toEqual([])
      expect(shown(html!), lang).toBe(text)
    }
    // a language it doesn't know, or none, is not highlighted: the page shows the text
    expect(highlight('<script>', 'nosuchlanguage')).toBeNull()
    expect(highlight('<script>', '')).toBeNull()
  })

  test('a source that is no web address links nowhere', () => {
    const html = mdBlock('See [1], [2] and [3].', SOURCES)
    const links = [...html.matchAll(/href="([^"]*)"/g)].map((m) => m[1])
    expect(links).toEqual(['#', 'https://example.com/&quot;onmouseover=&quot;alert(1)', '#'])
  })
})

/** A citation, as it is written. */
const cite = (n: number, url: string, title: string) =>
  `<a class="cite" href="${url}" target="_blank" rel="noopener" title="${title}">${n}</a>`

describe('markdown', () => {
  test('paragraphs, with a line break for each line', () => {
    expect(mdBlock('one\ntwo\n\nthree')).toBe('<p>one<br>two</p><p>three</p>')
    expect(mdBlock('')).toBe('')
  })

  test('headings start at the third level, under the page’s own', () => {
    expect(mdBlock('# A\n## B\n#### D\n###### F')).toBe(
      '<h3 class="mdh">A</h3><h4 class="mdh">B</h4><h6 class="mdh">D</h6><h6 class="mdh">F</h6>',
    )
    // a mark without a space is no heading
    expect(mdBlock('#hash')).toBe('<p>#hash</p>')
  })

  test('inline code, bold, italics, struck text and links', () => {
    expect(mdBlock('`code` **bold** *it* ~~no~~ [a link](https://example.com/a?b=1&c=2)')).toBe(
      '<p><code class="inl">code</code> <strong>bold</strong> <em>it</em> <s>no</s> ' +
        '<a href="https://example.com/a?b=1&amp;c=2" target="_blank" rel="noopener">a link</a></p>',
    )
    // a star with a space after it is a star
    expect(mdBlock('2 * 3 * 4')).toBe('<p>2 * 3 * 4</p>')
    // only a web address, or one for mail, is a link
    expect(mdBlock('[a](ftp://example.com) [b](/local) [c](mailto:a@example.com)')).toBe(
      '<p>[a](ftp://example.com) [b](/local) ' +
        '<a href="mailto:a@example.com" target="_blank" rel="noopener">c</a></p>',
    )
  })

  test('a web address is a link when it is written with its scheme', () => {
    expect(mdBlock('see https://example.com/a and main.rs')).toBe(
      '<p>see <a href="https://example.com/a" target="_blank" rel="noopener">' +
        'https://example.com/a</a> and main.rs</p>',
    )
  })

  test('a picture is a link to it, and isn’t fetched', () => {
    expect(mdBlock('![a fox](https://example.com/fox.png)')).toBe(
      '<p>!<a href="https://example.com/fox.png" target="_blank" rel="noopener">a fox</a></p>',
    )
  })

  test('indented text stays text, and a quote is a quote', () => {
    expect(mdBlock('    let a = 1')).toBe('<p>let a = 1</p>')
    expect(mdBlock('> said')).toBe('<blockquote><p>said</p></blockquote>')
  })

  test('bulleted lists', () => {
    expect(mdBlock('- a\n- b\n\nafter')).toBe('<ul><li>a</li><li>b</li></ul><p>after</p>')
  })

  test('numbered lists, which count on from where they start', () => {
    expect(mdBlock('1. a\n2. b')).toBe('<ol><li>a</li><li>b</li></ol>')
    expect(mdBlock('3. c\n4. d')).toBe('<ol start="3"><li>c</li><li>d</li></ol>')
    expect(mdBlock('- a\n1. b')).toBe('<ul><li>a</li></ul><ol><li>b</li></ol>')
    // a number too long to be an item's is text
    expect(mdBlock('1234567890. x')).toBe('<p>1234567890. x</p>')
  })

  test('tables, without their rule line, which aligns the columns', () => {
    expect(mdBlock('| a | b |\n|---|:--|\n| 1 | **2** |')).toBe(
      '<div class="tablewrap"><table class="table mdtable">' +
        '<thead><tr><th>a</th><th style="text-align:left">b</th></tr></thead>' +
        '<tbody><tr><td>1</td><td style="text-align:left"><strong>2</strong></td></tr></tbody>' +
        '</table></div>',
    )
  })

  test('a code block in a list is drawn where it is, under its language', () => {
    // (a language the highlighter doesn't know, so the code is the same before it has loaded)
    expect(mdBlock('- so:\n  ```Mermaid title\n  graph TD\n  ```')).toBe(
      '<ul><li>so:<div class="codeblock"><div class="codehead"><span>mermaid</span></div>' +
        '<pre><code>graph TD</code></pre></div></li></ul>',
    )
  })

  test('citations link to the turn’s sources, and only to those it has', () => {
    const sources = [{ url: 'https://a.example', title: 'A' }, { url: 'https://b.example' }]
    expect(mdBlock('x [1]', sources)).toBe(`<p>x ${cite(1, 'https://a.example', 'A')}</p>`)
    expect(mdBlock('[1, 2]', sources)).toBe(
      `<p>${cite(1, 'https://a.example', 'A')}${cite(2, 'https://b.example', 'https://b.example')}</p>`,
    )
    expect(mdBlock('[3] [0] [1, 3]', sources)).toBe('<p>[3] [0] [1, 3]</p>')
    expect(mdBlock('[1]')).toBe('<p>[1]</p>')
    expect(mdBlock('[1]', [])).toBe('<p>[1]</p>')
  })

  test('formulas become MathML, and money stays money', () => {
    expect(mdBlock('$x^2$')).toMatch(/^<p><math><semantics>.*<msup>.*<\/semantics><\/math><\/p>$/)
    expect(mdBlock('$$x$$')).toMatch(/^<span class="mathblock"><math display="block">/)
    expect(mdBlock('so $$x$$ it is')).toMatch(
      /^<p>so <span class="mathblock"><math display="block">/,
    )
    expect(mdBlock('\\(x\\) and \\[y\\]')).toMatch(/<math>.*<math display="block">/)
    expect(mdBlock('It costs $5 and $10.')).toBe('<p>It costs $5 and $10.</p>')
    expect(mdBlock('\\$5')).toBe('<p>$5</p>')
    // in code, and in a link's address, a dollar is a dollar
    expect(mdBlock('`$x$`')).toBe('<p><code class="inl">$x$</code></p>')
    expect(mdBlock('[a](https://example.com/$x$)')).toContain('href="https://example.com/$x$"')
    // the formula's source goes with it, escaped
    expect(mdBlock('$a<b$')).toContain(
      '<annotation encoding="application/x-tex">a&lt;b</annotation>',
    )
  })

  test('a formula that doesn’t read stays as it was written', () => {
    expect(mdBlock('$\\frac{1}{$')).toBe('<p>$\\frac{1}{$</p>')
  })

  test('a command it doesn’t know is shown by name, in the formula', () => {
    expect(mdBlock('$\\nosuchcommand x$')).toContain(
      '<mtext class="mathunk">\\nosuchcommand</mtext><mi>x</mi>',
    )
  })
})

describe('fenced code blocks', () => {
  test('split a reply into prose and code', () => {
    expect(segments('before\n```JS title\nlet a\n```\nafter')).toEqual([
      { kind: 'prose', html: '<p>before</p>\n' },
      { kind: 'code', text: 'let a\n', lang: 'js', closed: true },
      { kind: 'prose', html: '<p>after</p>\n' },
    ])
    expect(segments('just prose')).toEqual([{ kind: 'prose', html: '<p>just prose</p>\n' }])
    expect(segments('')).toEqual([])
  })

  test('one still being written runs to the end', () => {
    expect(segments('a\n```py\nprint(1)\n``')).toEqual([
      { kind: 'prose', html: '<p>a</p>\n' },
      { kind: 'code', text: 'print(1)\n``', lang: 'py', closed: false },
    ])
    expect(codeBlocks('```py\nprint(1)\n```\n```\n')).toEqual([
      { kind: 'code', text: 'print(1)\n', lang: 'py', closed: true },
      { kind: 'code', text: '', lang: '', closed: false },
    ])
  })

  test('a whole HTML page can be previewed once its block has closed', () => {
    const [page] = codeBlocks('```html\n<p>hi</p>\n```')
    expect(isHtmlPage(page!)).toBe(true)
    const [unnamed] = codeBlocks('```\n<!DOCTYPE html><html></html>\n```')
    expect(isHtmlPage(unnamed!)).toBe(true)
    const [writing] = codeBlocks('```html\n<p>hi')
    expect(isHtmlPage(writing!)).toBe(false)
    const [script] = codeBlocks('```js\nlet a\n```')
    expect(isHtmlPage(script!)).toBe(false)
    expect(isHtmlPage({ kind: 'prose', html: '<html>' })).toBe(false)
  })
})
