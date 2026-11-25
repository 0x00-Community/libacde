import { Event, fire, type EventTarget } from '../../core/event'
import { G, getters, host } from '../../core/host'
import { parsedHooks, tokenList, type DOMTokenList } from '../element'
import { env, resolveUrl } from '../env'
import { activeHooks } from '../focus'
import { HTMLElement, register } from '../html'
import { bool, string } from '../reflect'
import { loadedHooks } from '../page'
import { dom, existing, ID, lifecycle, wrap } from '../realm'
import { deliver, ownOrigin, RemoteWindow } from './remote'

export interface FrameSource {
  readonly url: string
  readonly srcdoc: string | null
  readonly parentOrigin: string
}

type Letter = [kind: string, origin: string, data: Uint8Array | null]

export interface IframesNative {
  open(element: number, source: FrameSource): number | null
  close(frame: number): void
  input(frame: number, event: { readonly type: string }): void
  post(frame: number, ...letter: Letter): void
  onEvent(listener: (frame: number, ...letter: Letter) => void): void
  postParent(...letter: Letter): void
  onParent(listener: (...letter: Letter) => void): void
}

let iframes: IframesNative | null = null
const opened = new Map<number, HTMLIFrameElement>()

export function installIframes(global: EventTarget, native: IframesNative | undefined, parentOrigin: string | null): RemoteWindow | null {
  iframes = native ?? null
  if (!iframes) return null
  const own = iframes
  own.onEvent((frame, kind, origin, data) => {
    const element = opened.get(frame)
    if (element && kind === 'message') deliver(global, origin, data, element[WINDOW])
    else if (element && kind === 'load') fire(element, new Event('load'))
  })
  if (parentOrigin === null) return null
  const parent: RemoteWindow = new RemoteWindow({
    send: (data) => own.postParent('message', ownOrigin(), data),
    origin: () => parentOrigin,
    open: () => true,
    focus: () => {},
    up: () => parent,
  })
  own.onParent((kind, origin, data) => {
    if (kind === 'message') deliver(global, origin, data, parent)
  })
  loadedHooks.push(() => own.postParent('load', ownOrigin(), null))
  return parent
}

const SANDBOX = Symbol('sandbox')
const FRAME = Symbol('frame')
const WINDOW = Symbol('window')
const ORIGIN = Symbol('origin')
const SANDBOX_TOKENS = [
  'allow-downloads', 'allow-forms', 'allow-modals', 'allow-orientation-lock', 'allow-pointer-lock', 'allow-popups',
  'allow-popups-to-escape-sandbox', 'allow-presentation', 'allow-same-origin', 'allow-scripts', 'allow-top-navigation',
  'allow-top-navigation-by-user-activation',
]
const STRINGS = ['srcdoc', 'name', 'allow', 'width', 'height', 'loading', 'referrerPolicy', 'align', 'scrolling', 'frameBorder']

export class HTMLIFrameElement extends HTMLElement {
  [FRAME]: number | null = null;
  [WINDOW]: RemoteWindow | null = null;
  [ORIGIN] = 'null'

  get contentWindow(): RemoteWindow | null {
    return this[FRAME] === null ? null : this[WINDOW]
  }

  get sandbox(): DOMTokenList {
    return tokenList(this, SANDBOX, 'sandbox', SANDBOX_TOKENS)
  }
  getSVGDocument(): null {
    return null
  }
}
getters(HTMLIFrameElement.prototype, { contentDocument: null })
string(HTMLIFrameElement.prototype, 'src')
for (const name of STRINGS) string(HTMLIFrameElement.prototype, name, name.toLowerCase())
bool(HTMLIFrameElement.prototype, 'allowFullscreen', 'allowfullscreen')
register(HTMLIFrameElement, 'iframe')

export function frameOf(element: unknown): number | null {
  return element instanceof HTMLIFrameElement ? element[FRAME] : null
}

function activate(id: number, active: boolean): void {
  const frame = frameOf(existing(id))
  if (frame !== null) iframes?.input(frame, { type: active ? 'activate' : 'deactivate' })
}

function source(frame: HTMLIFrameElement): FrameSource {
  const srcdoc = frame.getAttribute('srcdoc')
  const src = frame.getAttribute('src')
  const parentOrigin = ownOrigin()
  if (srcdoc === null && src) return { url: resolveUrl(src), srcdoc: null, parentOrigin }
  return { url: env.url, srcdoc: srcdoc ?? '', parentOrigin }
}

function remote(frame: HTMLIFrameElement, id: number, own: IframesNative): RemoteWindow {
  return new RemoteWindow({
    send: (data) => own.post(id, 'message', ownOrigin(), data),
    origin: () => frame[ORIGIN],
    open: () => frame[FRAME] === id,
    focus: () => frame.focus(),
    up: () => G,
  })
}

function open(frame: HTMLIFrameElement): void {
  if (frame[FRAME] !== null || !iframes) return
  const given = source(frame)
  const id = iframes.open(frame[ID], given)
  if (id === null) return
  frame[FRAME] = id
  frame[ORIGIN] = given.srcdoc === null ? (host.parseUrl(given.url, null)?.origin ?? 'null') : given.parentOrigin
  frame[WINDOW] = remote(frame, id, iframes)
  opened.set(id, frame)
}

function close(frame: HTMLIFrameElement): void {
  if (frame[FRAME] === null) return
  iframes?.close(frame[FRAME])
  opened.delete(frame[FRAME])
  frame[FRAME] = null
}

lifecycle.connected.push((node) => {
  if (node instanceof HTMLIFrameElement) open(node)
})
lifecycle.disconnected.push((node) => {
  if (node instanceof HTMLIFrameElement) close(node)
})
activeHooks.push(activate)
parsedHooks.push((container) => {
  for (const id of dom.querySelectorAll(container[ID], 'iframe')) {
    const frame = wrap<HTMLIFrameElement>(id)
    if (frame?.isConnected) open(frame)
  }
})
