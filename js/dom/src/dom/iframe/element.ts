import { getters } from '../../core/host'
import { parsedHooks, tokenList, type DOMTokenList } from '../element'
import { env, resolveUrl } from '../env'
import { activeHooks } from '../focus'
import { HTMLElement, register } from '../html'
import { bool, string } from '../reflect'
import { dom, existing, ID, lifecycle, wrap } from '../realm'

export interface FrameSource {
  readonly url: string
  readonly srcdoc: string | null
}

export interface IframesNative {
  open(element: number, source: FrameSource): number | null
  close(frame: number): void
  input(frame: number, event: { readonly type: string }): void
}

let iframes: IframesNative | null = null

export function installIframes(native: IframesNative | undefined): void {
  iframes = native ?? null
}

const SANDBOX = Symbol('sandbox')
const FRAME = Symbol('frame')
const SANDBOX_TOKENS = [
  'allow-downloads', 'allow-forms', 'allow-modals', 'allow-orientation-lock', 'allow-pointer-lock', 'allow-popups',
  'allow-popups-to-escape-sandbox', 'allow-presentation', 'allow-same-origin', 'allow-scripts', 'allow-top-navigation',
  'allow-top-navigation-by-user-activation',
]
const STRINGS = ['srcdoc', 'name', 'allow', 'width', 'height', 'loading', 'referrerPolicy', 'align', 'scrolling', 'frameBorder']

export class HTMLIFrameElement extends HTMLElement {
  [FRAME]: number | null = null

  get sandbox(): DOMTokenList {
    return tokenList(this, SANDBOX, 'sandbox', SANDBOX_TOKENS)
  }
  getSVGDocument(): null {
    return null
  }
}
getters(HTMLIFrameElement.prototype, { contentWindow: null, contentDocument: null })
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
  if (srcdoc === null && src) return { url: resolveUrl(src), srcdoc: null }
  return { url: env.url, srcdoc: srcdoc ?? '' }
}

function open(frame: HTMLIFrameElement): void {
  if (frame[FRAME] === null && iframes) frame[FRAME] = iframes.open(frame[ID], source(frame))
}

function close(frame: HTMLIFrameElement): void {
  if (frame[FRAME] !== null) iframes?.close(frame[FRAME])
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
