import { guarded, host } from '../../core/host'
import { now as clockNow } from '../../core/clock'
import { parsedHooks, type Element } from '../element'
import { documentBase, env } from '../env'
import { HTMLMetaElement } from '../html'
import { documentId, dom, ID, lifecycle, wrap } from '../realm'
import { replaceLocation } from '../window'

const state = {
  document: 0,
  declared: false,
  loadedAt: null as number | null,
  due: null as { url: string; seconds: number } | null,
}

const WHITESPACE = /[\t\n\f\r ]/

export function parseRefresh(input: string): { seconds: number; url: string | null } | null {
  let position = 0
  const at = () => input[position]
  const skipWhitespace = () => {
    while (position < input.length && WHITESPACE.test(at()!)) position++
  }
  skipWhitespace()
  const timeStart = position
  while (position < input.length && /[0-9]/.test(at()!)) position++
  const timeString = input.slice(timeStart, position)
  if (timeString === '' && at() !== '.') return null
  const seconds = timeString === '' ? 0 : Number.parseInt(timeString, 10)
  while (position < input.length && /[0-9.]/.test(at()!)) position++
  let urlString: string | null = null
  if (position < input.length) {
    if (at() !== ';' && at() !== ',' && !WHITESPACE.test(at()!)) return null
    skipWhitespace()
    if (at() === ';' || at() === ',') position++
    skipWhitespace()
  }
  if (position < input.length) {
    urlString = input.slice(position)
    const named = () => {
      for (const letter of 'url') {
        if (at()?.toLowerCase() !== letter) return false
        position++
      }
      skipWhitespace()
      if (at() !== '=') return false
      position++
      skipWhitespace()
      return true
    }
    if (at()?.toLowerCase() !== 'u' || named()) {
      const quote = at() === '"' || at() === "'" ? at()! : ''
      if (quote) position++
      urlString = input.slice(position)
      const end = quote ? urlString.indexOf(quote) : -1
      if (end >= 0) urlString = urlString.slice(0, end)
    }
  }
  return { seconds, url: urlString }
}

export function refreshReset(): void {
  state.document++
  state.declared = false
  state.loadedAt = null
  state.due = null
}

export function refreshDeclared(content: string | null): void {
  if (state.declared || !content) return
  const refresh = parseRefresh(content)
  if (!refresh) return
  const url = refresh.url === null ? env.url : host.parseUrl(refresh.url, documentBase.url())?.href
  if (!url) return
  state.declared = true
  state.due = { seconds: refresh.seconds, url }
  if (state.loadedAt !== null) schedule()
}

export function refreshLoaded(): void {
  state.loadedAt = clockNow()
  if (state.due) schedule()
}

function schedule(): void {
  const due = state.due!
  const document = state.document
  const wait = Math.max(0, state.loadedAt! + due.seconds * 1000 - clockNow())
  host.setTimer(Math.min(wait, 2 ** 31 - 1), () => guarded(() => {
    if (state.document !== document) return
    state.due = null
    replaceLocation(due.url)
  }), true)
}

const REFRESH = 'meta[http-equiv]'

function inserted(id: number): void {
  if (dom.getAttribute(id, 'http-equiv')?.trim().toLowerCase() !== 'refresh') return
  const meta = wrap<Element>(id)
  if (meta?.isConnected && meta.getRootNode() === wrap(documentId)) refreshDeclared(dom.getAttribute(id, 'content'))
}

parsedHooks.push((container) => {
  for (const id of dom.querySelectorAll(container[ID], REFRESH)) inserted(id)
})

lifecycle.connected.push((node) => {
  if (node instanceof HTMLMetaElement) inserted(node[ID])
})
