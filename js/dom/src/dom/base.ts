import { host } from '../core/host'
import { NONE } from '../native'
import { flags } from './element'
import { documentBase, documentUrlWatch, env } from './env'
import { documentId, dom, treeWatch } from './realm'

let frozen: { readonly id: number; readonly href: string; readonly url: string } | null = null
let told = ''

export const baseWatch = { renderer: (_url: string): void => {} }

export function baseUrl(): string {
  return frozen?.url ?? env.url
}

export function againstDocumentUrl(href: string): string {
  return host.parseUrl(href, env.url)?.href ?? href
}

function freeze(href: string): string {
  const parsed = host.parseUrl(href, env.url)
  return !parsed || parsed.protocol === 'data:' || parsed.protocol === 'javascript:' ? env.url : parsed.href
}

function origin(url: string): string {
  return host.parseUrl(url, null)?.origin ?? 'null'
}

function tell(url: string): void {
  if (url === told) return
  told = url
  baseWatch.renderer(url)
}

export function settleBase(): void {
  const id = flags.baseElements ? dom.querySelector(documentId, 'base[href]') : NONE
  if (id === NONE) frozen = null
  else {
    const href = dom.getAttribute(id, 'href') ?? ''
    if (frozen?.id !== id || frozen.href !== href) frozen = { id, href, url: freeze(href) }
  }
  const base = baseUrl()
  tell(base === env.url || origin(base) === origin(env.url) ? base : env.url)
}

export function resetBase(): void {
  frozen = null
  told = ''
  tell(env.url)
}

documentBase.url = baseUrl
documentUrlWatch.changed = settleBase
treeWatch.changed = () => {
  if (flags.baseElements) settleBase()
}
