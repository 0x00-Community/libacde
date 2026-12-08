import { readFileSync, stat } from './sys/fs'
import { dirname, join, normalize } from './sys/path'

interface DocumentResponse {
  status: number
  headers: { get(name: string): string | null }
  text(): Promise<string>
}

interface DocumentFetch {
  fetch(url: string, init?: object): Promise<DocumentResponse>
  open(url: string): unknown
}

export class PageSource {
  static readonly ORIGIN = 'http://acde.local'

  static element(document: Document, tag: string, className: string | null, style: string | null, text?: string): HTMLElement {
    const element = document.createElement(tag)
    if (className) element.className = className
    if (style) element.setAttribute('style', style)
    if (text !== undefined) element.textContent = text
    return element
  }

  static escape(text: string): string {
    return text.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`)
  }

  static window(app: { label: string; entry: string }, theme: string): string {
    return `<!doctype html><html lang="zh-Hans"><head><meta charset="utf-8"><title>${PageSource.escape(app.label)}</title><style>${theme}
html, body { margin: 0; width: 100%; height: 100%; overflow: hidden; }
body { font-family: var(--f-sans, sans-serif); color: var(--ink, #1d1d1f); background: var(--paper, #fff); -webkit-font-smoothing: antialiased; }
#app { display: block; width: 100%; height: 100%; overflow: auto; font-size: initial; line-height: normal; }
</style></head><body><div id="app" class="w-app"></div>
<script type="module">import self from 'acde:window'; const app = (await import(${JSON.stringify(app.entry)})).default; self.mount(app)</script></body></html>`
  }

  /** the URL class of this global: a page's is acde-dom's, there only once it is installed. Missing, it is an error
   * of the caller's order, not an invalid URL (a try around a parse would read it as one, and quietly answer wrong) */
  static #URL(): typeof globalThis.URL {
    const given = (globalThis as { URL?: typeof globalThis.URL }).URL
    if (typeof given !== 'function') throw new Error('PageSource: this global has no URL yet (a page has one once acde-dom is installed)')
    return given
  }

  static #parse(url: string, base?: string): URL | null {
    const Url = PageSource.#URL()
    try {
      return new Url(url, base)
    } catch {
      return null
    }
  }

  static isHtml(entry: string): boolean {
    return /\.html?$/i.test(entry.split(/[?#]/)[0]!) || PageSource.isServer(entry)
  }

  static isServer(entry: string): boolean {
    return entry.split(/[?#]/)[0]!.endsWith('/')
  }

  /** the page the app's backend serves at url, and the URL it ends at after redirects: the document's URL */
  static async served(window: DocumentFetch, url: string): Promise<{ text: string; type: string; url: string }> {
    try {
      const fetched = await PageSource.#document(window, url)
      if ('away' in fetched) return PageSource.#notice(url, `went on to ${fetched.away}, which opens outside this app`)
      return { text: await fetched.response.text(), type: fetched.response.headers.get('content-type') ?? 'text/html', url: fetched.url }
    } catch (error) {
      return PageSource.#notice(url, String((error as Error)?.message ?? error))
    }
  }

  /** as served, but null when the backend has no page at url (404), so the caller can open the app's entry instead */
  static async servedIfFound(window: DocumentFetch, url: string): Promise<{ text: string; type: string; url: string } | null> {
    try {
      const fetched = await PageSource.#document(window, url)
      if ('away' in fetched) return PageSource.#notice(url, `went on to ${fetched.away}, which opens outside this app`)
      if (fetched.response.status === 404) return null
      return { text: await fetched.response.text(), type: fetched.response.headers.get('content-type') ?? 'text/html', url: fetched.url }
    } catch (error) {
      return PageSource.#notice(url, String((error as Error)?.message ?? error))
    }
  }

  /**
   * whether a window whose entry is a packaged page asks the app's backend for the document at url, as a browser asks
   * the server: the page can reach a backend (reachable: the app declares one and the page has the backend transport,
   * the same that routes its fetch to it), and url is a page of the backend (fromBackend)
   */
  static asksBackend(
    entry: string,
    url: string | null | undefined,
    resources: readonly { prefix: string; dirs: readonly string[] }[],
    reachable: boolean,
  ): boolean {
    return reachable && PageSource.isHtml(entry) && !PageSource.isServer(entry) && PageSource.fromBackend(entry, url, resources)
  }

  /** url is on the app's origin, is no file of the app's packages, and is not the entry's own page URL */
  static fromBackend(entry: string, url: string | null | undefined, resources: readonly { prefix: string; dirs: readonly string[] }[]): boolean {
    if (!url) return false
    const parsed = PageSource.#parse(url)
    if (!parsed || parsed.origin !== PageSource.ORIGIN) return false
    if (parsed.pathname === PageSource.#parse(PageSource.pageUrl(entry, resources))?.pathname) return false
    return PageSource.file(parsed.pathname, resources) === null
  }

  static #notice(url: string, message: string): { text: string; type: string; url: string } {
    const esc = PageSource.escape
    const head = `<!doctype html><html><head><meta charset="utf-8"><title>${esc(url)}</title></head>`
    const body = `<body style="font: 14px/1.5 system-ui, sans-serif; padding: 24px"><p>${esc(url)}: ${esc(message)}</p></body></html>`
    return { text: head + body, type: 'text/html', url }
  }

  static readonly #REDIRECTS = new Set([301, 302, 303, 307, 308])
  static readonly #MAX_REDIRECTS = 20
  static readonly #ACCEPT = 'text/html,application/xhtml+xml,*/*;q=0.8'

  static async #document(
    window: DocumentFetch,
    url: string,
  ): Promise<{ readonly response: DocumentResponse; readonly url: string } | { readonly away: string }> {
    let at = url
    for (let hops = 0; hops <= PageSource.#MAX_REDIRECTS; hops++) {
      const response = await window.fetch(at, { redirect: 'manual', headers: { accept: PageSource.#ACCEPT } })
      const location = PageSource.#REDIRECTS.has(response.status) ? response.headers.get('location') : null
      if (location === null) return { response, url: at }
      const next = new (PageSource.#URL())(location, at)
      if (/^https?:$/.test(next.protocol) && next.origin !== PageSource.ORIGIN) {
        window.open(next.href)
        return { away: next.href }
      }
      at = next.href
    }
    throw new Error('too many redirects')
  }

  static html(entry: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    const file = PageSource.file(entry, resources)
    if (!file) throw new Error(`${entry}: not a file of the installed packages' assets`)
    return readFileSync(file, 'utf8')
  }

  static rooted(entry: string, resources: readonly { prefix: string; dirs: string[] }[]): { prefix: string; dirs: string[] }[] {
    const path = entry.split(/[?#]/)[0]!
    const dir = PageSource.isServer(path) ? path : `${dirname(normalize(path))}/`.replace(/\/+$/, '/')
    const match = PageSource.#longest(dir, resources)
    if (!match || match.prefix === '/') return [...resources]
    const root = resources.find((r) => r.prefix === '/')
    return [{ prefix: '/', dirs: [...match.dirs, ...(root?.dirs ?? [])] }, ...resources.filter((r) => r.prefix !== '/')]
  }

  static pageUrl(entry: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    const path = normalize(entry.split(/[?#]/)[0]!)
    const match = PageSource.isServer(entry) ? undefined : PageSource.#longest(path, resources)
    if (!match || match.prefix === '/') return `${PageSource.ORIGIN}/`
    const inside = `/${path.slice(match.prefix.length)}`.replace(/(^|\/)index\.html?$/i, '$1')
    return `${PageSource.ORIGIN}${inside}`
  }

  static assetUrl(path: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    const match = PageSource.#longest(path, resources)
    return `${PageSource.ORIGIN}/${match ? path.slice(match.prefix.length) : path.replace(/^\/+/, '')}`
  }

  static htmlFor(entry: string, url: string | null | undefined, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    if (!url) return entry
    const path = PageSource.#parse(url)?.pathname
    if (path === undefined) return entry
    return PageSource.isHtml(path) && PageSource.file(path, resources) ? path : entry
  }

  static file(path: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string | null {
    let clean: string
    try {
      clean = normalize(decodeURIComponent(path.split(/[?#]/)[0]!))
    } catch {
      return null
    }
    if (!clean.startsWith('/')) return null
    const match = PageSource.#longest(clean, resources)
    if (!match) return null
    for (const dir of match.dirs) {
      const file = join(dir, clean.slice(match.prefix.length))
      if (file.startsWith(dir.endsWith('/') ? dir : `${dir}/`) && stat(file)?.isFile) return file
    }
    return null
  }

  static #longest<T extends { prefix: string }>(path: string, resources: readonly T[]): T | undefined {
    let best: T | undefined
    for (const r of resources) if (path.startsWith(r.prefix) && (!best || r.prefix.length > best.prefix.length)) best = r
    return best
  }
}
