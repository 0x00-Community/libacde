import type { CookieNative } from '../native'
import { appSchemes, HOME_ORIGIN } from './schemes'
export type Header = [name: string, value: string]

export type Tainting = 'basic' | 'cors' | 'opaque' | 'opaqueredirect'

/** a response the runtime fetched from the network: it followed the redirects, checked CORS and kept only the headers the page may see */
export interface NetworkHead {
  readonly url: string
  readonly redirected: boolean
  readonly tainting: Tainting
}

/** what the page asks of a request to the network; the runtime stamps the origin and may only do less than this asks */
export interface DialOptions {
  readonly mode: string
  readonly redirect: string
  readonly credentials: string
  readonly tainted?: boolean
}

export type HttpEvent =
  | ({ type: 'head'; status: number; statusText: string; headers: Header[] } & Partial<NetworkHead>)
  | { type: 'chunk'; data: Uint8Array }
  | { type: 'end' }
  | { type: 'error'; message: string }

export type WsEvent =
  | { type: 'open'; protocol: string; extensions: string }
  | { type: 'message'; text?: string; data?: Uint8Array }
  | { type: 'close'; code: number; reason: string; wasClean: boolean }
  | { type: 'error'; message: string }

export interface BackendTransport {
  readonly port: number | null
  request(to: number | string, method: string, path: string, headers: Header[], body: Uint8Array | number | null, onEvent: (event: HttpEvent) => void, cookies: boolean, options?: DialOptions): number
  write(id: number, piece: Uint8Array): Promise<boolean>
  finish(id: number, error?: string): void
  /** the same request, waited for: its events up to `end` or `error`. Blocks the thread: a worker may make it to anywhere, a page
   * only to its app's own backend (to the network it throws); a worker or page that is stopping gets an `error` at once */
  requestSync?(to: number | string, method: string, path: string, headers: Header[], body: Uint8Array | null, cookies: boolean, options?: DialOptions): HttpEvent[]
  abort(id: number): unknown
  websocket(to: number | string, path: string, headers: Header[], protocols: string[], onEvent: (event: WsEvent) => void, cookies: boolean): number
  send(id: number, data: string | Uint8Array): unknown
  close(id: number, code?: number, reason?: string): unknown
}

export let transport: BackendTransport | null = null

export function installBackendTransport(given: BackendTransport | null): void {
  transport = given
}

export function backendPort(): number | null {
  return transport?.port ?? null
}

export interface BackendTarget {
  readonly port: number
  /** a path of the app's (`/…`), or the whole URL of an app scheme's, which the runtime sends with that scheme named */
  readonly path: string
  readonly host: string
  /** whose the answer is: the app's home origin or an app scheme's (CORS between them), or null (as before, the page's own) */
  readonly origin: string | null
  readonly scheme?: boolean
}

export interface RemoteTarget {
  readonly url: string
  readonly origin: string
}

export type Target = BackendTarget | RemoteTarget

export function isRemote(target: Target): target is RemoteTarget {
  return 'url' in target
}

export function dialOf(target: Target): [to: number | string, path: string] {
  return isRemote(target) ? [target.url, ''] : [target.port, target.path]
}

type UrlParts = { readonly protocol: string; readonly host: string; readonly hostname: string; readonly port: string; readonly pathname: string; readonly search: string; readonly origin: string; readonly href: string; readonly hash: string }

const LOOPBACK = new Set(['localhost', '127.0.0.1', '[::1]', '0.0.0.0'])
const SECURE: Record<string, boolean> = { 'http:': false, 'ws:': false, 'https:': true, 'wss:': true }

const HOME: UrlParts = { protocol: 'http:', host: 'acde.local', hostname: 'acde.local', port: '', pathname: '/', search: '', origin: HOME_ORIGIN, href: `${HOME_ORIGIN}/`, hash: '' }

export function backendTarget(url: UrlParts, own: UrlParts): Target | null {
  if (!transport) return null
  const backend = transport.port
  const app = appSchemes.ownsOrigin(own.origin)
  if (app && appSchemes.has(url.protocol)) {
    if (backend === null) return null
    return { port: backend, path: url.hash ? url.href.slice(0, -url.hash.length) : url.href.replace(/#$/, ''), host: url.host, origin: url.origin, scheme: true }
  }
  if (!(url.protocol in SECURE)) return null
  const path = (url.pathname || '/') + url.search
  const base = app ? HOME : own
  if (url.hostname.toLowerCase() === base.hostname.toLowerCase()) {
    return url.host === base.host && SECURE[url.protocol] === SECURE[base.protocol] && backend !== null ? { port: backend, path, host: 'localhost', origin: app ? HOME_ORIGIN : null } : null
  }
  if (backend !== null && LOOPBACK.has(url.hostname.toLowerCase())) {
    const port = url.port ? Number(url.port) : SECURE[url.protocol] ? 443 : 80
    return { port, path, host: url.port ? `localhost:${port}` : 'localhost', origin: null }
  }
  return { url: url.hash ? url.href.slice(0, -url.hash.length) : url.href, origin: url.origin }
}

const FORBIDDEN = new Set([
  'host', 'connection', 'content-length', 'transfer-encoding', 'upgrade', 'keep-alive', 'te', 'trailer', 'cookie', 'cookie2', 'origin', 'expect', 'proxy-connection',
  'accept-charset', 'accept-encoding', 'access-control-request-headers', 'access-control-request-method', 'date', 'dnt', 'referer', 'via',
  'sec-websocket-key', 'sec-websocket-version', 'sec-websocket-extensions', 'sec-websocket-protocol',
])

export function allowedHeaders(page: Iterable<readonly [string, string]>): Header[] {
  const out: Header[] = []
  for (const [name, value] of page) {
    const lower = name.toLowerCase()
    if (!FORBIDDEN.has(lower) && !lower.startsWith('proxy-') && !lower.startsWith('sec-')) out.push([name, value])
  }
  return out
}

/** a cross-origin request between the app's own origins (its home and its schemes'): CORS applies, as between sites */
export function crossApp(target: Target, own: string): boolean {
  return !isRemote(target) && target.origin !== null && (target.origin === 'null' || target.origin !== own)
}

/** the Origin a request from a document of origin `own` to its app's backend carries: the document's own origin, written as the
 * backend sees its home (`http://localhost`) when the document is the home origin's */
export function originHeader(target: BackendTarget, own: string): string {
  if (target.origin === HOME_ORIGIN && own === HOME_ORIGIN) return `http://${target.host}`
  if (target.origin === null && !appSchemes.ownsOrigin(own)) return `http://${target.host}`
  return own
}

export function requestHeaders(page: Iterable<readonly [string, string]>, target: BackendTarget, origin: string | null): Header[] {
  const out: Header[] = [['host', target.host], ...allowedHeaders(page)]
  if (origin !== null) out.push(['origin', origin])
  return out
}

export function carriesCookies(target: Target, own: string, credentials: boolean): boolean {
  return credentials && !isRemote(target) && !target.scheme && !crossApp(target, own)
}

interface Cookie {
  readonly name: string
  readonly value: string
  readonly path: string
  readonly expires: number | null
  readonly created: number
}

function pathOf(target: string): string {
  const q = target.search(/[?#]/)
  return q < 0 ? target : target.slice(0, q)
}

function defaultPath(target: string): string {
  const path = pathOf(target)
  if (!path.startsWith('/')) return '/'
  const slash = path.lastIndexOf('/')
  return slash <= 0 ? '/' : path.slice(0, slash)
}

function pathMatches(path: string, cookiePath: string): boolean {
  if (path === cookiePath) return true
  if (!path.startsWith(cookiePath)) return false
  return cookiePath.endsWith('/') || path[cookiePath.length] === '/'
}

let created = 0
let shared: CookieNative | null = null

export function useCookieJar(jar: CookieNative | undefined): void {
  shared = jar ?? null
}

export const cookies = {
  jar: new Map<string, Cookie>(),

  store(line: string, target: string): void {
    if (shared) return shared.set(String(line), target)
    const [pair = '', ...attributes] = String(line).split(';')
    const eq = pair.indexOf('=')
    const name = eq < 0 ? '' : pair.slice(0, eq).trim()
    const value = (eq < 0 ? pair : pair.slice(eq + 1)).trim()
    if (!name && !value) return
    let path: string | null = null
    let expires: number | null = null
    let maxAge: number | null = null
    for (const attribute of attributes) {
      const at = attribute.indexOf('=')
      const key = (at < 0 ? attribute : attribute.slice(0, at)).trim().toLowerCase()
      const val = at < 0 ? '' : attribute.slice(at + 1).trim()
      if (key === 'httponly') return
      if (key === 'path' && val.startsWith('/')) path = val
      else if (key === 'expires') {
        const time = Date.parse(val)
        if (!Number.isNaN(time)) expires = time
      } else if (key === 'max-age' && /^-?\d+$/.test(val)) maxAge = Number(val)
    }
    if (maxAge !== null) expires = maxAge <= 0 ? 0 : Date.now() + maxAge * 1000
    path ??= defaultPath(target)
    const key = `${name}\n${path}`
    const old = cookies.jar.get(key)
    if (expires !== null && expires <= Date.now()) {
      cookies.jar.delete(key)
      return
    }
    cookies.jar.set(key, { name, value, path, expires, created: old?.created ?? created++ })
  },

  header(target: string): string {
    if (shared) return shared.get(target)
    const path = pathOf(target) || '/'
    const now = Date.now()
    const out: Cookie[] = []
    for (const [key, cookie] of cookies.jar) {
      if (cookie.expires !== null && cookie.expires <= now) {
        cookies.jar.delete(key)
        continue
      }
      if (pathMatches(path, cookie.path)) out.push(cookie)
    }
    out.sort((a, b) => b.path.length - a.path.length || a.created - b.created)
    return out.map((c) => (c.name ? `${c.name}=${c.value}` : c.value)).join('; ')
  },
}
