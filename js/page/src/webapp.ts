import { appSchemes, hostTime, SEVERED, type OpenedPeer, type SessionHandoff, type WebInternals } from '@acde/dom'
import { PageSource } from './page'
import { WindowSelf } from './remote'
import type { Rpc } from './rpc'
import type { DialogNatives } from './native'
import { Level, Log } from './log'

export const NAVIGATION = { navigation: true } as const

interface WindowEvents {
  on(name: 'beforeclose', handler: () => unknown): () => boolean
}

export class WebAppPage {
  static reloadable(page: WebInternals, rpc: Rpc, name: string, say = (level: Level, line: string) => Log.write(level, 'acde_host', line)): void {
    let leaving = false
    page.env.reload = (session) => {
      if (leaving) return
      if (!WindowSelf.unload(page.window as never)) return say(Level.Info, `[${name}] the page stays (beforeunload)`)
      leaving = true
      hostTime.setTimeout(() => {
        void rpc.call('window', 'reload', [page.env.url, session ?? null]).catch((error: Error) => say(Level.Warn, `[${name}] window.reload: ${error.message}`))
      })
    }
    const window = page.window as unknown as EventTarget
    window.addEventListener('keydown', (event) => {
      const key = event as KeyboardEvent
      const reload = key.key === 'F5' || (key.ctrlKey && !key.altKey && !key.metaKey && key.key.toLowerCase() === 'r')
      if (reload && !key.repeat) hostTime.setTimeout(() => key.defaultPrevented || page.env.reload())
    })
  }

  readonly #page: WebInternals
  readonly #rpc: Rpc
  readonly #name: string
  readonly #alerts: string[] = []
  readonly #opens: true | 'needs-multiple' | 'not-here'
  #hinted = false
  readonly #opened = new Map<number, () => void>()
  #title: string | null = null
  #leaving = false
  onTitle: (title: string) => void = () => {}

  constructor(page: WebInternals, rpc: Rpc, name: string, dialogs: DialogNatives | null = null, opens: true | 'needs-multiple' | 'not-here' = 'not-here') {
    this.#page = page
    this.#rpc = rpc
    this.#name = name
    this.#opens = opens
    const env = page.env
    env.close = () => {
      if (this.#leave()) this.#afterTask('close')
    }
    env.reload = (session) => {
      if (this.#leave()) this.#afterTask('reload', env.url, session ?? null)
    }
    env.navigate = (url, target, session) => this.#navigate(url, target, session ?? null)
    env.open = (url) => this.#open(url)
    env.alert = (message) => this.#alert(message)
    env.dialog = dialogs && ((kind, message, value) => this.#dialog(dialogs, kind, message, value))
  }

  loaded(html: boolean): void {
    const document = this.#page.document as unknown as Document
    const window = this.#page.window as unknown as { MutationObserver: typeof MutationObserver }
    this.#title = html ? null : document.title
    this.#syncTitle()
    const observer = new window.MutationObserver(() => {
      this.#observeTitle(observer)
      this.#syncTitle()
    })
    this.#observeTitle(observer)
    if (html) this.#call('ready')
  }

  #observeTitle(observer: MutationObserver): void {
    const document = this.#page.document as unknown as Document
    observer.disconnect()
    if (document.head) observer.observe(document.head, { childList: true })
    const title = document.querySelector('title')
    if (!title) return
    observer.observe(title, { childList: true })
    for (let node = title.firstChild; node; node = node.nextSibling) if (node.nodeType === 3) observer.observe(node, { characterData: true })
  }

  #syncTitle(): void {
    const title = (this.#page.document as unknown as Document).title
    if (!title || title === this.#title) return
    this.#title = title
    this.onTitle(title)
    this.#call('setTitle', title)
  }

  #navigate(url: string, target: string, session: SessionHandoff | null): void {
    if (url.startsWith(`${PageSource.ORIGIN}/`) || appSchemes.documentUrl(url)) {
      if (this.#leave()) this.#afterTask('reload', url, session, NAVIGATION)
      return
    }
    if (/^https?:\/\//i.test(url)) return this.#call('openUrl', url)
    if (appSchemes.url(url)) return Log.write(Level.Warn, 'acde_host', `[${this.#name}] does not follow ${url}: a document lives only at a URL of a standard scheme of the app's with a host`)
    Log.write(Level.Info, 'acde_host', `[${this.#name}] does not follow ${url} (${target})`)
  }

  openedClosed(window: number): void {
    this.#opened.get(window)?.()
    this.#opened.delete(window)
  }

  #open(url: string): OpenedPeer | null {
    if (url === '' || url === 'about:blank') return this.#opens === true ? this.#pending() : this.#stays()
    if (url.startsWith(`${PageSource.ORIGIN}/`)) return this.#opens === true ? this.#window(url) : this.#stays()
    if (appSchemes.documentUrl(url)) return null
    if (/^https?:\/\//i.test(url)) {
      this.#call('openUrl', url)
      return SEVERED
    }
    Log.write(Level.Info, 'acde_host', `[${this.#name}] does not open ${url} in a new window`)
    return SEVERED
  }

  #stays(): null {
    if (this.#hinted) return null
    this.#hinted = true
    const why = this.#opens === 'needs-multiple'
      ? 'the app opens one window; add "multiple": true to acde.config.jsonc to let window.open and target=_blank open new windows'
      : 'this session opens no new windows for a page yet'
    console.warn(`window.open: the page loads in this window instead of a new one: ${why}`)
    return null
  }

  #pending(): OpenedPeer {
    let bound: OpenedPeer | null = null
    let closed = false
    return {
      send: (data, target) => bound?.send(data, target),
      origin: () => PageSource.ORIGIN,
      open: () => !closed && (bound === null || bound.open()),
      focus: () => bound?.focus(),
      up: () => null,
      close: () => {
        closed = true
        bound?.close()
      },
      navigate: (url, replace) => {
        if (closed) return
        if (bound) return bound.navigate(url, replace)
        bound = this.#open(url)
        if (bound !== null) return
        closed = true
        Log.write(Level.Info, 'acde_host', `[${this.#name}] does not open ${url} in a new window`)
      },
    }
  }

  #window(url: string): OpenedPeer {
    let window: number | null = null
    let closed = false
    const waiting: ((window: number) => void)[] = []
    const when = (op: (window: number) => void) => (window === null ? void waiting.push(op) : op(window))
    const opened = (method: string, ...args: unknown[]) => (window: number) => this.#call('opened', window, method, ...args)
    void this.#rpc.call('window', 'open', [url]).then(
      (answer) => {
        const given = (answer as { window?: unknown } | null)?.window
        if (typeof given !== 'number' || given === 0) {
          closed = true
          return
        }
        window = given
        this.#opened.set(given, () => void (closed = true))
        for (const op of waiting.splice(0)) op(given)
      },
      (error: Error) => {
        closed = true
        waiting.length = 0
        Log.write(Level.Warn, 'acde_host', `[${this.#name}] window.open ${url}: ${error.message}`)
      },
    )
    return {
      send: () => {},
      origin: () => PageSource.ORIGIN,
      open: () => !closed,
      focus: () => when(opened('focus')),
      up: () => null,
      close: () => {
        if (closed) return
        closed = true
        when(opened('close'))
      },
      navigate: (next, replace) => {
        if (!closed) when(opened('navigate', next, replace))
      },
    }
  }

  #leave(): boolean {
    if (!this.#leaving && !WindowSelf.unload(this.#page.window as never)) {
      Log.write(Level.Info, 'acde_host', `[${this.#name}] the page stays (beforeunload)`)
      return false
    }
    this.#leaving = true
    return true
  }

  #dialog(dialogs: DialogNatives, kind: string, message: string, value: string | null): { accept: boolean; text?: string } | null {
    const token = dialogs.token()
    void this.#rpc.call('window', 'dialog', [{ kind, message, ...(value !== null && { value }), token }]).catch(() => undefined)
    return WebAppPage.answer(dialogs.wait(token))
  }

  static answer(json: string | null): { accept: boolean; text?: string } | null {
    const given = JSON.parse(json ?? 'null') as { accept?: unknown; text?: unknown } | null
    if (typeof given?.accept !== 'boolean') return null
    return { accept: given.accept, ...(typeof given.text === 'string' && { text: given.text }) }
  }

  #alert(message: string): void {
    Log.write(Level.Info, 'acde_host', `[${this.#name}] alert: ${message}`)
    this.#alerts.push(message)
    if (this.#alerts.length === 1) this.#showAlert()
  }

  #showAlert(): void {
    const message = this.#alerts[0]
    const document = this.#page.document as unknown as Document
    const parent = document.body ?? document.documentElement
    if (message === undefined || !parent) return
    const element = (tag: string, style: string, text?: string) => PageSource.element(document, tag, null, style, text)
    const overlay = element('div', 'position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.28);font:14px/1.5 system-ui,sans-serif')
    overlay.setAttribute('data-acde-alert', '')
    overlay.setAttribute('role', 'alertdialog')
    const box = element('div', 'box-sizing:border-box;display:flex;flex-direction:column;gap:14px;max-width:min(420px,calc(100% - 48px));min-width:240px;padding:20px 20px 14px;border-radius:12px;background:#fff;color:#1d1d1f;box-shadow:0 12px 40px rgba(0,0,0,.25)')
    const text = element('div', 'white-space:pre-wrap;overflow-wrap:anywhere;max-height:60vh;overflow:auto', message)
    const ok = element('button', 'align-self:flex-end;min-width:72px;padding:6px 14px;border:0;border-radius:8px;background:#0a66ff;color:#fff;font:inherit;cursor:pointer', '确定')
    const dismiss = (event: Event) => {
      event.preventDefault()
      event.stopPropagation()
      overlay.remove()
      this.#alerts.shift()
      this.#showAlert()
    }
    ok.addEventListener('click', dismiss)
    overlay.addEventListener('keydown', (event) => {
      const key = (event as KeyboardEvent).key
      if (key === 'Enter' || key === 'Escape' || key === ' ') dismiss(event)
    })
    box.append(text, ok)
    overlay.append(box)
    parent.append(overlay)
    ok.focus()
  }

  #afterTask(method: 'close' | 'reload', ...args: unknown[]): void {
    hostTime.setTimeout(() => this.#call(method, ...args))
  }

  #call(method: string, ...args: unknown[]): void {
    void this.#rpc.call('window', method, args).catch((error: Error) => Log.write(Level.Warn, 'acde_host', `[${this.#name}] window.${method}: ${error.message}`))
  }
}

export class WindowTitle {
  readonly #set: (title: string) => void
  readonly #fallback: string
  #shown: string | null = null
  #given = false

  constructor(set: (title: string) => void, fallback: string) {
    this.#set = set
    this.#fallback = fallback
  }

  show(title: string): void {
    if (title) this.#given = true
    else if (this.#given) return
    const text = title || this.#fallback
    if (text === this.#shown) return
    this.#shown = text
    this.#set(text)
  }
}
