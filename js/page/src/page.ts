import { readFileSync, stat } from './sys/fs'
import { dirname, join, normalize } from './sys/path'

interface DocumentResponse {
  ok: boolean
  status: number
  headers: { get(name: string): string | null }
  text(): Promise<string>
}

interface DocumentFetch {
  fetch(url: string, init?: object): Promise<DocumentResponse>
  open(url: string): unknown
}

type Fetched = { readonly response: DocumentResponse; readonly url: string } | { readonly away: string }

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

  static isHtml(entry: string): boolean {
    return /\.html?$/i.test(entry.split(/[?#]/)[0]!) || PageSource.isServer(entry)
  }

  static isServer(entry: string): boolean {
    return entry.split(/[?#]/)[0]!.endsWith('/')
  }

  /** The document a server-rendered app's backend answers for `url` (whatever it is), or a page that says why there is
   * none. `url` is where it lives, as for `backendPage`. */
  static async served(window: DocumentFetch, url: string): Promise<{ text: string; type: string; url: string }> {
    try {
      const fetched = await PageSource.#document(window, url)
      if ('away' in fetched) return PageSource.#notice(url, `went on to ${fetched.away}, which opens outside this app`)
      const { response } = fetched
      return { text: await response.text(), type: response.headers.get('content-type') ?? 'text/html', url: fetched.url }
    } catch (error) {
      return PageSource.#notice(url, String((error as Error)?.message ?? error))
    }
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

  static async #document(window: DocumentFetch, url: string): Promise<Fetched> {
    let at = url
    for (let hops = 0; hops <= PageSource.#MAX_REDIRECTS; hops++) {
      const response = await window.fetch(at, { redirect: 'manual', headers: { accept: PageSource.#ACCEPT, [PageSource.DOCUMENT_HEADER]: '1' } })
      const location = PageSource.#REDIRECTS.has(response.status) ? response.headers.get('location') : null
      if (location === null) return { response, url: PageSource.#own(at) ? at : url }
      const next = new globalThis.URL(location, at)
      if (/^https?:$/.test(next.protocol) && next.origin !== PageSource.ORIGIN) {
        window.open(next.href)
        return { away: next.href }
      }
      at = next.href
    }
    throw new Error('too many redirects')
  }

  static #own(url: string): boolean {
    return new globalThis.URL(url).origin === PageSource.ORIGIN
  }

  /** Whether a window of an app with a backend should ask the backend for the document at `url`: a page URL of the
   * app's origin whose path is not one of its asset files (an app that serves pages itself, like an Electron app's
   * own scheme). The entry stays the answer when the backend does not give HTML (a single-page app's route). */
  static fromBackend(url: string | null | undefined, isAsset: (url: string) => boolean): boolean {
    if (!url) return false
    let parsed: URL
    try {
      parsed = new globalThis.URL(url)
    } catch {
      return false
    }
    return parsed.origin === PageSource.ORIGIN && parsed.pathname !== '/' && !isAsset(`${parsed.origin}${parsed.pathname}`)
  }

  /** on a window's request to its backend for its document: the runtime follows a redirect and the document takes the
   * address it lands on, so a backend redirects only a runtime that says so (older ones keep the address asked for) */
  static readonly DOCUMENT_HEADER = 'acde-document'

  /** The document the backend answers for `url`, or null when it answers anything but a successful HTML page.
   * `url` is where the document lives: the address the backend redirected to, when it did and that is of the app's
   * origin (a browser's document has its response's URL), otherwise the one asked for. */
  static async backendPage(window: DocumentFetch, url: string): Promise<{ text: string; type: string; url: string } | null> {
    try {
      const fetched = await PageSource.#document(window, url)
      if ('away' in fetched) return null
      const { response } = fetched
      const type = response.headers.get('content-type') ?? ''
      if (!response.ok || !/^(text\/html|application\/xhtml\+xml)\b/i.test(type)) return null
      return { text: await response.text(), type, url: fetched.url }
    } catch {
      return null
    }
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
    // a dot folder of the app with a prefix of its own (Electron Forge's /app/<id>/.webpack/) is under the page's root
    // too: the root serves no dot segment, so this takes nothing the root would have served
    const dotted = resources
      .filter((r) => r.prefix !== match.prefix && r.prefix.startsWith(match.prefix) && /^\.[^/]+\/$/.test(r.prefix.slice(match.prefix.length)))
      .map((r) => ({ prefix: `/${r.prefix.slice(match.prefix.length)}`, dirs: r.dirs }))
    return [{ prefix: '/', dirs: [...match.dirs, ...(root?.dirs ?? [])] }, ...dotted, ...resources.filter((r) => r.prefix !== '/')]
  }

  static pageUrl(entry: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    const path = normalize(entry.split(/[?#]/)[0]!)
    const match = PageSource.isServer(entry) ? undefined : PageSource.#longest(path, resources)
    if (!match || match.prefix === '/') return `${PageSource.ORIGIN}/`
    const inside = `/${path.slice(match.prefix.length)}`.replace(/(^|\/)index\.html?$/i, '$1')
    return `${PageSource.ORIGIN}${inside}`
  }

  /** The page of the app's origin at `path` (`/…`, with any query; not `//host`), or null for anything else. */
  static ownPage(path: unknown): string | null {
    if (typeof path !== 'string' || !path.startsWith('/') || path.startsWith('//') || path.includes('\\')) return null
    try {
      const url = new globalThis.URL(path, PageSource.ORIGIN)
      return url.origin === PageSource.ORIGIN && !url.hash ? url.href : null
    } catch {
      return null
    }
  }

  static assetUrl(path: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    const match = PageSource.#longest(path, resources)
    return `${PageSource.ORIGIN}/${match ? path.slice(match.prefix.length) : path.replace(/^\/+/, '')}`
  }

  static htmlFor(entry: string, url: string | null | undefined, resources: readonly { prefix: string; dirs: readonly string[] }[]): string {
    if (!url) return entry
    let path: string
    try {
      path = new globalThis.URL(url).pathname
    } catch {
      return entry
    }
    return PageSource.isHtml(path) && PageSource.file(path, resources) ? path : entry
  }

  /** the path of the app's HTML file at `url` of its origin, or null when it is no such file */
  static htmlFile(url: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string | null {
    let parsed: URL
    try {
      parsed = new globalThis.URL(url)
    } catch {
      return null
    }
    if (parsed.origin !== PageSource.ORIGIN || !PageSource.isHtml(parsed.pathname) || PageSource.isServer(parsed.pathname)) return null
    return PageSource.file(parsed.pathname, resources) ? parsed.pathname : null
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
