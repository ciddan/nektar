// A small WebDriver client (https://www.w3.org/TR/webdriver2/), just what the app tests use. It
// talks to WebKitGTK's own driver, WebKitWebDriver, which starts the app and drives its window.

/** how WebDriver marks an element in its JSON */
const ELEMENT = 'element-6066-11e4-a52e-4f735466cecf'

export const KEY = { enter: '', escape: '' }

interface ElementRef {
  [ELEMENT]: string
}

export class WebDriverError extends Error {}

export class Session {
  private constructor(
    private readonly driver: string,
    private readonly id: string,
    /** how long finding an element waits for it to appear */
    private readonly implicitMs: number,
  ) {}

  /** Starts a session: the driver starts the app. */
  static async start(driver: string, options: object, implicitMs = 5000): Promise<Session> {
    const { sessionId } = await call<{ sessionId: string }>(driver, 'POST', '/session', {
      capabilities: { alwaysMatch: options },
    })
    return new Session(driver, sessionId, implicitMs)
  }

  command<T>(method: string, path: string, body?: object): Promise<T> {
    return call(this.driver, method, `/session/${this.id}${path}`, body)
  }

  /** Ends the session, which closes the app. */
  async end() {
    await this.command('DELETE', '')
  }

  url = () => this.command<string>('GET', '/url')
  goto = (url: string) => this.command('POST', '/url', { url })
  reload = () => this.command('POST', '/refresh', {})

  /** Runs a function body in the page and returns its result. */
  run<T>(body: string, ...args: unknown[]): Promise<T> {
    return this.command('POST', '/execute/sync', { script: body, args })
  }

  /** The first element matching a CSS selector, and containing `hasText` when given, waiting
   * for it to appear. */
  async find(css: string, hasText?: string): Promise<Element> {
    const deadline = Date.now() + this.implicitMs
    for (;;) {
      const refs = await this.command<ElementRef[]>('POST', '/elements', {
        using: 'css selector',
        value: css,
      })
      for (const ref of refs) {
        const element = new Element(this, ref[ELEMENT])
        if (hasText === undefined || (await element.textContent()).includes(hasText)) return element
      }
      if (Date.now() > deadline) {
        const which = hasText === undefined ? css : `${css} with "${hasText}"`
        throw new WebDriverError(`no element ${which}`)
      }
      await sleep(100)
    }
  }

  /** Clicks the first element `find` finds, waiting until it can be clicked: visible, and in
   * place (not sliding in). */
  async click(css: string, hasText?: string) {
    const deadline = Date.now() + this.implicitMs
    for (;;) {
      try {
        const element = await this.find(css, hasText)
        await this.still(element, deadline)
        return await element.click()
      } catch (e) {
        if (!(e instanceof WebDriverError) || !e.message.includes('not interactable')) throw e
        if (Date.now() > deadline) throw e
        await sleep(100)
      }
    }
  }

  /** Clicks the middle of an element `times` times in a row with the mouse, as a person
   * double- or triple-clicks. */
  async clickTimes(element: Element, times: number) {
    const click = [
      { type: 'pointerDown', button: 0 },
      { type: 'pointerUp', button: 0 },
    ]
    await this.command('POST', '/actions', {
      actions: [
        {
          type: 'pointer',
          id: 'mouse',
          parameters: { pointerType: 'mouse' },
          actions: [
            { type: 'pointerMove', origin: element.ref, x: 0, y: 0 },
            ...Array.from({ length: times }, () => click).flat(),
          ],
        },
      ],
    })
    await this.command('DELETE', '/actions')
  }

  /** Waits for an element to stay where it is for a moment (or until `deadline`). An element
   * in a frame is measured in the frame, so it doesn't move when the frame does. */
  async still(element: Element, deadline = Date.now() + this.implicitMs) {
    const where = () =>
      this.run<string>('return JSON.stringify(arguments[0].getBoundingClientRect())', element.ref)
    let before = await where()
    for (;;) {
      await sleep(50)
      const now = await where()
      if (now === before || Date.now() > deadline) return
      before = now
    }
  }

  /** How many elements match a CSS selector now. */
  count(css: string): Promise<number> {
    return this.run('return document.querySelectorAll(arguments[0]).length', css)
  }

  /** The text of the first element matching a CSS selector, or '' while there is none. */
  text(css: string): Promise<string> {
    return this.run('return document.querySelector(arguments[0])?.innerText ?? ""', css)
  }

  /** Commands now go to the frame `frame`; `null` goes back to the page. */
  async enterFrame(frame: Element | null) {
    if (frame) await this.command('POST', '/frame', { id: frame.ref })
    else await this.command('POST', '/frame', { id: null })
  }

  async screenshot(): Promise<Buffer> {
    return Buffer.from(await this.command<string>('GET', '/screenshot'), 'base64')
  }
}

export class Element {
  constructor(
    private readonly session: Session,
    private readonly id: string,
  ) {}

  get ref(): ElementRef {
    return { [ELEMENT]: this.id }
  }

  click = () => this.session.command('POST', `/element/${this.id}/click`, {})
  /** Types into the element. For a file input, `text` is a file's path. */
  type = (text: string) => this.session.command('POST', `/element/${this.id}/value`, { text })
  clear = () => this.session.command('POST', `/element/${this.id}/clear`, {})
  /** All the text in the element, shown or not. (WebKitWebDriver's own text command leaves out
   * some text that is shown, as in a sidebar entry's title.) */
  textContent = () => this.session.run<string>('return arguments[0].textContent', this.ref)
  attribute = (name: string) =>
    this.session.command<string | null>('GET', `/element/${this.id}/attribute/${name}`)
}

async function call<T>(driver: string, method: string, path: string, body?: object): Promise<T> {
  const response = await fetch(driver + path, {
    method,
    headers: { 'content-type': 'application/json' },
    body: body && JSON.stringify(body),
  })
  const { value } = (await response.json()) as { value: T & { error?: string; message?: string } }
  if (!response.ok) {
    throw new WebDriverError(`${method} ${path}: ${value.error}: ${value.message}`)
  }
  return value
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))
