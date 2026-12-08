import { Event, fire, microtaskCheckpoint, type EventTarget } from '../core/event'
import { G, host, report } from '../core/host'
import { now as clockNow } from '../core/clock'
import { PERFORMANCE_INTERNALS, type Performance } from '../core/performance'
import { importFetching, scriptSource } from '../core/net'
import { URL } from '../core/url'
import { noteMarkup, parsed, type Element } from './element'
import type { Node } from './node'
import { documentBase, env, resolveUrl } from './env'
import { documentState, writing } from './document'
import { refreshLoaded, refreshReset } from './refresh'
import { documents } from './namespaces'
import { HTMLScriptElement } from './html'
import { detach, documentId, dom, ID, lifecycle, roots, strongIds, treeChanged, wrap, type Wrapper } from './realm'

const STARTED = Symbol('started')
let parsing = false
let pageLines: readonly string[] = []
type Script = HTMLScriptElement & { [STARTED]?: boolean }

const JS_TYPE = /^(text|application)\/(x-)?(java|ecma)script$/i
const XML_TYPE = /^(?:text\/xml|application\/xml|[^/]+\/[^/]+\+xml)$/

function documentType(contentType: string): string {
  const essence = contentType.split(';', 1)[0]!.trim().toLowerCase()
  return XML_TYPE.test(essence) ? essence : 'text/html'
}

function kind(script: Element): 'classic' | 'module' | 'importmap' | null {
  if (!env.scripting) return null
  const type = dom.getAttribute(script[ID], 'type')
  if (type === null || type === '' || JS_TYPE.test(type.trim())) return dom.hasAttribute(script[ID], 'nomodule') ? null : 'classic'
  const lower = type.trim().toLowerCase()
  return lower === 'module' ? 'module' : lower === 'importmap' ? 'importmap' : null
}

function specifierMap(value: unknown, base: string): [string, string][] {
  if (!value || typeof value !== 'object') return []
  const out: [string, string][] = []
  for (const [key, address] of Object.entries(value as Record<string, unknown>)) {
    if (typeof address !== 'string' || !key) continue
    const urlLike = /^(\.{0,2}\/)/.test(key) || URL.canParse(key)
    const from = urlLike ? new URL(key, base).href : key
    if (!URL.canParse(address, base)) continue
    out.push([from, new URL(address, base).href])
  }
  return out
}

function runImportMap(script: Script): void {
  try {
    const map = JSON.parse(dom.textContent(script[ID])) as { imports?: unknown; scopes?: Record<string, unknown> }
    const base = documentBase.url()
    const scopes = Object.entries(map.scopes ?? {}).map(([prefix, value]) => [new URL(prefix, base).href, specifierMap(value, base)] as [string, [string, string][]])
    host.addImportMap?.(specifierMap(map.imports, base), scopes)
  } catch (error) {
    report(error)
    host.setTimer(0, () => fire(script, new Event('error')))
  }
}

async function classicSource(url: string): Promise<string> {
  const bytes = host.readAsset(url)
  if (bytes) return host.decode(bytes, 'utf-8', false, false)
  return scriptSource(url)
}

let inlineCount = 0

function inlineUrl(): string {
  const url = new URL(documentBase.url())
  url.hash = `inline-${inlineCount++}`
  return url.href
}

function inlineColumn(lineText: string, text: string): number {
  const first = text.split('\n', 1)[0]!
  if (first.length < text.length) return lineText.endsWith(first) ? lineText.length - first.length : 0
  const at = lineText.indexOf(`>${text}</`)
  return at < 0 ? 0 : at + 1
}

function inlineSource(script: Script): string {
  const text = dom.textContent(script[ID])
  const named = /^\/\/[#@] sourceURL=/m.test(text) ? text : `${text}\n//# sourceURL=${env.url}`
  const line = dom.scriptLine(script[ID])
  const lineText = pageLines[line - 1]
  if (lineText === undefined) return named
  return '\n'.repeat(line - 1) + ' '.repeat(inlineColumn(lineText, text)) + named
}

function execute(script: Script, source: string, url: string, checkpoint = false): void {
  const outer = documentState.currentScript
  documentState.currentScript = script
  try {
    host.runScript(source, url)
  } catch (error) {
    report(error)
  }
  try {
    if (checkpoint) microtaskCheckpoint()
  } finally {
    documentState.currentScript = outer
  }
}

function executeInTask(script: Script, source: string, url: string): Promise<void> {
  return new Promise((resolve) => {
    host.setTimer(0, () => {
      execute(script, source, url, true)
      resolve()
    })
  })
}

async function runClassic(script: Script, inserted = false): Promise<void> {
  const src = dom.getAttribute(script[ID], 'src')
  if (src === null) {
    const source = inlineSource(script)
    return inserted ? execute(script, source, inlineUrl()) : executeInTask(script, source, inlineUrl())
  }
  const url = resolveUrl(src)
  let source: string
  try {
    source = await classicSource(url)
  } catch (error) {
    report(error)
    fire(script, new Event('error'))
    return
  }
  await executeInTask(script, source, url)
  fire(script, new Event('load'))
}

function blocking(script: Script): boolean {
  return !(dom.hasAttribute(script[ID], 'src') && dom.hasAttribute(script[ID], 'async'))
}

async function runModule(script: Script): Promise<void> {
  const src = dom.getAttribute(script[ID], 'src')
  try {
    if (src !== null) {
      const url = resolveUrl(src)
      await importFetching(url, () => host.importModule(url))
    } else {
      const source = inlineSource(script), url = inlineUrl()
      await importFetching(url, () => host.runModule(source, url))
    }
    if (src !== null) fire(script, new Event('load'))
  } catch (error) {
    report(error)
    if (src !== null) fire(script, new Event('error'))
  }
}

function parsePage(source: string, contentType: string): Script[] {
  parsing = true
  try {
    noteMarkup(source)
    const type = documentType(contentType)
    pageLines = type === 'text/html' ? source.split(/\r\n?|\n/) : []
    documentBase.reset()
    if (type === 'text/html') dom.parseDocument(source)
    else {
      documents.xml = true
      dom.parseXmlDocument(source, type)
    }
    documentState.kind = dom.documentInfo(documentId)
    treeChanged()
    documentBase.changed()
    roots()
    parsed(wrap<Node>(documentId)!)
    const scripts = [...dom.querySelectorAll(documentId, 'script')].map((id) => wrap<Script>(id)!)
    for (const script of scripts) script[STARTED] = true
    return scripts
  } finally {
    parsing = false
  }
}

export const loadedHooks: (() => void)[] = []

function navigationTimes(): ReturnType<Performance[typeof PERFORMANCE_INTERNALS]['navigation']> | null {
  const performance = (G as unknown as { performance?: Performance }).performance
  if (!performance?.[PERFORMANCE_INTERNALS]) return null
  return performance[PERFORMANCE_INTERNALS].navigation(env.url ?? '', 'navigate')
}

export function loadPage(source: string, contentType = 'text/html'): Promise<void> {
  return load(source, contentType, false)
}

/** what document.open / write / close wrote after load: the new document. The window's load event is not fired again
 * (the old page's load handler would run again, and may write again) */
function loadWritten(source: string): void {
  void load(source, 'text/html', true)
}

writing.load = loadWritten

async function load(source: string, contentType: string, written: boolean): Promise<void> {
  const old = strongIds().filter((id) => id !== documentId)
  if (old.length) detach(old)
  const times = written ? null : navigationTimes()
  if (times) times.responseEnd = clockNow()
  documentState.readyState = 'loading'
  refreshReset()
  const scripts = parsePage(source, contentType)
  for (const script of scripts) if (kind(script) === 'importmap') runImportMap(script)
  for (const script of scripts) {
    if (kind(script) !== 'classic') continue
    if (blocking(script)) await runClassic(script)
    else void runClassic(script)
  }
  for (const script of scripts) if (kind(script) === 'module') void runModule(script)
  const document = wrap<EventTarget>(documentId)!
  documentState.readyState = 'interactive'
  if (times) times.domInteractive = clockNow()
  fire(document, new Event('readystatechange'))
  if (times) times.domContentLoadedEventStart = clockNow()
  fire(document, new Event('DOMContentLoaded', { bubbles: true }))
  if (times) times.domContentLoadedEventEnd = clockNow()
  documentState.readyState = 'complete'
  if (times) times.domComplete = clockNow()
  fire(document, new Event('readystatechange'))
  if (!written) {
    if (times) times.loadEventStart = clockNow()
    fire(G as unknown as EventTarget, new Event('load'))
    if (times) times.loadEventEnd = clockNow()
    fire(G as unknown as EventTarget, new Event('pageshow'))
  }
  refreshLoaded()
  for (const hook of loadedHooks) hook()
}

lifecycle.connected.push((node: Wrapper) => {
  if (!(node instanceof HTMLScriptElement)) return
  const script = node as Script
  if (script[STARTED] || parsing) return
  const type = kind(script)
  if (!type) return
  if (!dom.hasAttribute(script[ID], 'src') && dom.textContent(script[ID]) === '') return
  script[STARTED] = true
  if (type === 'classic') void runClassic(script, true)
  else if (type === 'importmap') runImportMap(script)
  else void runModule(script)
})
