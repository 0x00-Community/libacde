import { DOMException } from '../core/exception'
import { getters, tag } from '../core/host'
import { Ns } from '../native'
import type { Element } from './element'
import { LOCAL, NS } from './element'
import { SHADOW_ROOT } from './events'
import { focusedElement } from './focus'
import { pointerLockElement } from './pointerlock'
import { DocumentFragment, markShadowChildren } from './node'
import { CONNECTED, dom, GROUP, HOLDER, ID, idOf, inner } from './realm'
import { adoptedStyleSheets } from './adopted'
import { getSelection, type Selection } from './range'

const HOST = Symbol('host')
const MODE = Symbol('mode')
const DELEGATES_FOCUS = Symbol('delegatesFocus')
const VALID_HOSTS = new Set(['article', 'aside', 'blockquote', 'body', 'div', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'main', 'nav', 'p', 'section', 'span'])

export class ShadowRoot extends DocumentFragment {
  declare [HOST]: Element
  declare [HOLDER]: Element
  declare [MODE]: string
  declare [DELEGATES_FOCUS]: boolean

  get host(): Element {
    return this[HOST]
  }
  get mode(): string {
    return this[MODE]
  }
  get delegatesFocus(): boolean {
    return this[DELEGATES_FOCUS]
  }
  override get parentNode(): null {
    return null
  }
  get activeElement(): Element | null {
    const focused = focusedElement()
    return focused && focused !== this[HOST] && this[HOST].contains(focused) ? focused : null
  }

  get pointerLockElement(): Element | null {
    const locked = pointerLockElement()
    return locked && locked !== this[HOST] && this[HOST].contains(locked) ? locked : null
  }

  get innerHTML(): string {
    return this[HOST].innerHTML
  }
  set innerHTML(html: string) {
    this[HOST].innerHTML = html
    markShadowChildren(dom.childNodes(this[ID]))
  }

  getSelection(): Selection {
    return getSelection()
  }

  elementFromPoint(x: number, y: number): Element | null {
    return (this[HOST].ownerDocument as unknown as { elementFromPoint(x: number, y: number): Element | null }).elementFromPoint(x, y)
  }

  elementsFromPoint(x: number, y: number): Element[] {
    return (this[HOST].ownerDocument as unknown as { elementsFromPoint(x: number, y: number): Element[] }).elementsFromPoint(x, y)
  }

  getAnimations(): unknown[] {
    return []
  }
}
getters(ShadowRoot.prototype, { slotAssignment: 'named', clonable: false, serializable: false, styleSheets: () => [] })
Object.defineProperty(ShadowRoot.prototype, CONNECTED, {
  get(this: ShadowRoot) {
    return this[HOST][CONNECTED]
  },
  set() {},
  configurable: true,
})
Object.defineProperty(ShadowRoot.prototype, GROUP, {
  get(this: ShadowRoot) {
    return this[HOST][GROUP]
  },
  set() {},
  configurable: true,
})
adoptedStyleSheets(ShadowRoot.prototype, (root) => idOf(inner((root as ShadowRoot)[HOST], 'ownerDocument')), 'ShadowRoot')
tag(ShadowRoot)

export function attachShadow(host: Element, init: { mode?: string; delegatesFocus?: boolean }): ShadowRoot {
  const holder = host as unknown as { [SHADOW_ROOT]?: ShadowRoot }
  if (host[NS] !== Ns.Html || (!VALID_HOSTS.has(host[LOCAL]) && !host[LOCAL].includes('-'))) throw new DOMException(`Failed to execute 'attachShadow' on 'Element': This element does not support attachShadow`, 'NotSupportedError')
  if (holder[SHADOW_ROOT]) throw new DOMException("Failed to execute 'attachShadow' on 'Element': Shadow root cannot be created on a host which already hosts a shadow tree.", 'NotSupportedError')
  if (init?.mode !== 'open' && init?.mode !== 'closed') throw new TypeError("Failed to execute 'attachShadow' on 'Element': The provided value must be 'open' or 'closed'.")
  const root = Object.create(ShadowRoot.prototype) as ShadowRoot
  ;(root as unknown as { [ID]: number })[ID] = host[ID]
  root[HOST] = host
  root[HOLDER] = host
  root[MODE] = init.mode
  root[DELEGATES_FOCUS] = !!init.delegatesFocus
  holder[SHADOW_ROOT] = root
  return root
}

export function shadowRootOf(host: Element): ShadowRoot | null {
  const root = (host as unknown as { [SHADOW_ROOT]?: ShadowRoot })[SHADOW_ROOT]
  return root && root[MODE] === 'open' ? root : null
}

