import { G } from '../core/host'
import { PERFORMANCE_INTERNALS, type Performance } from '../core/performance'
import { NONE, NodeType } from '../native'
import { documentState } from './document'
import { bodyId, documentId, dom, rootElementId, version, wrap } from './realm'

const BUDGET = 3000
const WHITE = new Set(['rgb(255, 255, 255)', 'rgba(255, 255, 255, 1)', '#ffffff', 'white'])
const CLEAR = new Set(['transparent', 'rgba(0, 0, 0, 0)', ''])
const MEDIA = new Set(['img', 'svg', 'canvas', 'video', 'image'])

function internals(): Performance[typeof PERFORMANCE_INTERNALS] | null {
  const performance = (G as unknown as { performance?: Performance }).performance
  return performance?.[PERFORMANCE_INTERNALS] ?? null
}

function visibleBox(values: Float64Array): boolean {
  for (let i = 0; i + 3 < values.length; i += 4) if (values[i + 2]! > 0 && values[i + 3]! > 0) return true
  return false
}

function style(id: number, property: string): string {
  return dom.computedStyle(id, '', property)
}

function shown(id: number): boolean {
  const visibility = style(id, 'visibility')
  if (visibility === 'hidden' || visibility === 'collapse') return false
  for (let at = id; at !== NONE && at !== documentId; at = dom.parent(at)) {
    if (dom.nodeType(at) === NodeType.Element && Number.parseFloat(style(at, 'opacity')) === 0) return false
  }
  return true
}

function contentfulMedia(id: number, name: string): boolean {
  if (!visibleBox(dom.clientRects(id))) return false
  if (name === 'img' || name === 'image') {
    const image = wrap<{ complete?: boolean; naturalWidth?: number }>(id)
    return !!image?.complete && (image.naturalWidth ?? 0) > 0
  }
  if (name === 'video') {
    const video = wrap<{ poster?: string; readyState?: number }>(id)
    return !!video?.poster || (video?.readyState ?? 0) >= 2
  }
  return name === 'canvas' || dom.firstChild(id) !== NONE
}

/** Where the scan for contentful content stopped: the DOM version it walks and the nodes still to visit. */
const scan = { version: -1, stack: [] as number[], done: false, idle: 0 }
/** Frames after which a finished walk of an unchanged DOM runs again (images and web fonts load without changing it). */
const AGAIN = 30

/**
 * Whether the document has painted contentful content (Paint Timing: text, images, SVG, canvas, video, background
 * images), or null when it was not walked this frame. The walk visits at most BUDGET nodes a frame and goes on from there the next frame; a DOM that has not
 * changed since a finished walk is walked again only every AGAIN frames.
 */
function contentful(): boolean | null {
  const root = rootElementId()
  if (root === NONE) return null
  if (scan.version !== version || (scan.done && ++scan.idle >= AGAIN)) {
    scan.version = version
    scan.stack = [root]
    scan.done = false
    scan.idle = 0
  } else if (scan.done) return null
  const stack = scan.stack
  let seen = 0
  while (stack.length && seen < BUDGET) {
    const id = stack.pop()!
    seen++
    const type = dom.nodeType(id)
    if (type === NodeType.Text) {
      const text = dom.data(id)
      if (/\S/.test(text) && visibleBox(dom.textRects(id, 0, text.length)) && shown(dom.parent(id))) return true
      continue
    }
    if (type !== NodeType.Element) continue
    const name = dom.localName(id)
    if (name === 'head' || name === 'script' || name === 'style' || name === 'template') continue
    if (style(id, 'display') === 'none') continue
    if (MEDIA.has(name)) {
      if (contentfulMedia(id, name) && shown(id)) return true
      if (name !== 'svg') continue
    }
    if (style(id, 'background-image').includes('url(') && visibleBox(dom.clientRects(id)) && shown(id)) return true
    const children = dom.childNodes(id)
    for (let i = children.length - 1; i >= 0; i--) stack.push(children[i]!)
  }
  scan.done = stack.length === 0
  return false
}

function backgroundPainted(): boolean {
  for (const id of [rootElementId(), bodyId()]) {
    if (id === NONE) continue
    const colour = style(id, 'background-color').trim().toLowerCase()
    if (!CLEAR.has(colour) && !WHITE.has(colour)) return true
  }
  return false
}

/**
 * Paint Timing: after a rendering update, the first one that paints anything other than the default background is
 * `first-paint`, the first one with contentful content `first-contentful-paint` (the time is the update's).
 */
export function markPaints(time: number): void {
  const timing = internals()
  if (!timing || timing.painted('first-contentful-paint') || documentState.hidden) return
  if (rootElementId() === NONE) return
  const content = contentful()
  if (content === null) return
  if (content || backgroundPainted()) timing.paint('first-paint', time)
  if (content) timing.paint('first-contentful-paint', time)
}
