import { NONE, NodeType } from '../native'
import type { Element } from './element'
import { cloneOf, Text, type Node } from './node'
import { Range } from './range'
import { dom, documentId, ID, wrap } from './realm'

export interface Point {
  readonly node: Node
  readonly offset: number
}

export interface Span {
  readonly start: Point
  readonly end: Point
}

export interface Deletion {
  readonly span: Span
  readonly apply: (() => Point) | null
}

const BLOCKS = new Set([
  'address', 'article', 'aside', 'blockquote', 'caption', 'dd', 'details', 'dialog', 'div', 'dl', 'dt', 'fieldset', 'figcaption', 'figure',
  'footer', 'form', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'hgroup', 'hr', 'li', 'main', 'menu', 'nav', 'ol', 'p', 'pre', 'section',
  'summary', 'table', 'tbody', 'td', 'tfoot', 'th', 'thead', 'tr', 'ul',
])
const SPLITS = new Set(['address', 'dd', 'div', 'dt', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'li', 'p', 'pre'])
const SEALED = new Set(['caption', 'table', 'tbody', 'td', 'tfoot', 'th', 'thead', 'tr', 'hr'])
const ATOMS = new Set([
  'br', 'img', 'hr', 'input', 'textarea', 'select', 'button', 'video', 'audio', 'canvas', 'iframe', 'embed', 'object', 'svg', 'math',
  'meter', 'progress', 'wbr', 'picture',
])
const HEADING = /^h[1-6]$/
const EMOJI = /\p{Extended_Pictographic}|\p{Regional_Indicator}|[‍⃣️]/u

let graphemes: Intl.Segmenter | null = null

export function deletionLength(text: string, offset: number, forward: boolean): number {
  if (forward ? offset >= text.length : offset <= 0) return 0
  graphemes ??= new Intl.Segmenter(undefined, { granularity: 'grapheme' })
  if (forward) {
    const segment = graphemes.segment(text).containing(offset)!
    return segment.index + segment.segment.length - offset
  }
  const segment = graphemes.segment(text).containing(offset - 1)!
  const cluster = text.slice(segment.index, offset)
  if (EMOJI.test(cluster)) return cluster.length
  const last = cluster.charCodeAt(cluster.length - 1)
  return last >= 0xdc00 && last <= 0xdfff && cluster.length > 1 ? 2 : 1
}

function isText(id: number): boolean {
  return dom.nodeType(id) === NodeType.Text
}

function isElement(id: number): boolean {
  return dom.nodeType(id) === NodeType.Element
}

function local(id: number): string {
  return isElement(id) ? dom.localName(id) : ''
}

function isBlock(id: number): boolean {
  return BLOCKS.has(local(id))
}

function isAtom(id: number): boolean {
  return ATOMS.has(local(id))
}

export function editingHostOf(node: number): number {
  let host = NONE
  let at = dom.nodeType(node) === NodeType.Element ? node : dom.parent(node)
  while (at !== NONE && dom.nodeType(at) === NodeType.Element) {
    const found = dom.closest(at, '[contenteditable]')
    if (found === NONE) break
    const value = dom.getAttribute(found, 'contenteditable')!.toLowerCase()
    if (value === 'false') break
    if (value === '' || value === 'true' || value === 'plaintext-only') host = found
    at = dom.parent(found)
  }
  return host
}

function editableElement(id: number): boolean {
  return editingHostOf(id) !== NONE
}

function enterable(id: number): boolean {
  return isElement(id) && !isAtom(id) && editableElement(id)
}

function children(id: number): Uint32Array {
  return dom.childNodes(id)
}

function length(id: number): number {
  return isText(id) ? dom.data(id).length : children(id).length
}

function indexIn(id: number): number {
  return children(dom.parent(id)).indexOf(id)
}

function node<T = Node>(id: number): T {
  return wrap<T>(id)!
}

function point(id: number, offset: number): Point {
  return { node: node(id), offset }
}

function contains(ancestor: number, id: number): boolean {
  for (let at = id; at !== NONE; at = dom.parent(at)) if (at === ancestor) return true
  return false
}

function createElement(name: string): Element {
  return node<{ createElement(name: string): Element }>(documentId).createElement(name)
}

export function plaintextOnly(host: Element): boolean {
  return (dom.getAttribute(host[ID], 'contenteditable') ?? '').toLowerCase() === 'plaintext-only'
}

export function holds(host: Element, at: Node): boolean {
  return contains(host[ID], at[ID])
}

function blockOf(id: number, host: number): number {
  for (let at = id; at !== NONE && at !== host; at = dom.parent(at)) if (isBlock(at)) return at
  return host
}

function visible(id: number): boolean {
  if (isText(id)) return dom.data(id).length > 0
  if (!isElement(id)) return false
  if (isAtom(id)) return local(id) !== 'br'
  for (const child of children(id)) if (visible(child)) return true
  return false
}

function hasBreak(id: number): boolean {
  if (local(id) === 'br') return true
  for (const child of children(id)) if (isElement(child) && hasBreak(child)) return true
  return false
}

function fill(block: number): Point | null {
  if (visible(block)) return null
  for (const child of [...children(block)]) if (isText(child)) node<Text>(child).remove()
  if (!hasBreak(block)) node<Element>(block).append(createElement('br'))
  return point(block, 0)
}

function pruneEmpty(id: number, stop: number): number {
  let at = id
  while (at !== stop && enterable(at) && !isBlock(at) && children(at).length === 0) {
    const parent = dom.parent(at)
    node<Element>(at).remove()
    at = parent
  }
  return at
}

function startOf(id: number): Point {
  let at = id
  for (;;) {
    if (isText(at)) return point(at, 0)
    const first = children(at)[0] ?? NONE
    if (first === NONE || !(isText(first) || enterable(first))) return point(at, 0)
    at = first
  }
}

export function caretStart(host: Element): Point {
  return startOf(host[ID])
}

function endOf(id: number): Point {
  if (!isText(id) && !enterable(id)) return point(dom.parent(id), indexIn(id) + 1)
  let at = id
  for (;;) {
    if (isText(at)) return point(at, dom.data(at).length)
    const kids = children(at)
    const last = kids.length ? kids[kids.length - 1]! : NONE
    if (last === NONE || !(isText(last) || enterable(last))) return point(at, kids.length)
    at = last
  }
}

function boundary(id: number): Point {
  return isText(id) ? point(id, 0) : point(dom.parent(id), indexIn(id))
}

function insertionPlace(id: number, offset: number): { text: number; offset: number } | { parent: number; index: number } {
  let at = id
  let index = offset
  for (;;) {
    if (isText(at)) return { text: at, offset: index }
    const kids = children(at)
    const before = index > 0 ? kids[index - 1]! : NONE
    const after = index < kids.length ? kids[index]! : NONE
    if (before !== NONE && isText(before)) return { text: before, offset: dom.data(before).length }
    if (after !== NONE && isText(after)) return { text: after, offset: 0 }
    if (after !== NONE && enterable(after)) {
      at = after
      index = 0
    } else if (before !== NONE && enterable(before) && !isBlock(before)) {
      at = before
      index = children(before).length
    } else return { parent: at, index }
  }
}

function placeholderAfter(id: number, host: number): number {
  const next = dom.nextSibling(id)
  if (next === NONE || local(next) !== 'br' || dom.nextSibling(next) !== NONE) return NONE
  const parent = dom.parent(next)
  if (parent !== host && !isBlock(parent)) return NONE
  const previous = dom.previousSibling(id)
  return previous === NONE || local(previous) === 'br' ? next : NONE
}

function contentAfter(id: number, host: number): boolean {
  for (let at = id; at !== host && at !== NONE; at = dom.parent(at)) {
    if (isBlock(at)) return false
    for (let next = dom.nextSibling(at); next !== NONE; next = dom.nextSibling(next)) {
      if (isBlock(next)) return false
      if (visible(next) || hasBreak(next)) return true
    }
  }
  return false
}

function textBefore(id: number, host: number): string {
  for (let at = id; at !== host && at !== NONE; at = dom.parent(at)) {
    for (let previous = dom.previousSibling(at); previous !== NONE; previous = dom.previousSibling(previous)) {
      const end = endOf(previous)
      if (isText(end.node[ID]) && end.offset > 0) return dom.data(end.node[ID])
    }
  }
  return ''
}

function textFollows(id: number, host: number): boolean {
  for (let at = id; at !== host && at !== NONE; at = dom.parent(at)) {
    for (let next = dom.nextSibling(at); next !== NONE; next = dom.nextSibling(next)) if (visible(next)) return true
  }
  return false
}

export function insertAt(host: Element, at: Point, text: string): Point {
  const place = insertionPlace(at.node[ID], at.offset)
  let target: Text
  let start: number
  if ('text' in place) {
    target = node<Text>(place.text)
    start = place.offset
    target.insertData(start, text)
  } else {
    target = new Text(text)
    start = 0
    node<Element>(place.parent).insertBefore(target, wrap<Node>(children(place.parent)[place.index] ?? NONE))
    const placeholder = placeholderAfter(target[ID], host[ID])
    if (placeholder !== NONE) node<Element>(placeholder).remove()
  }
  const end = start + text.length
  if (plaintextOnly(host)) {
    const data = target.data
    const before = start > 0 ? data[start - 1] : textBefore(target[ID], host[ID]).slice(-1)
    if (text && before === '\n' && data.slice(end) === '\n' && !textFollows(target[ID], host[ID])) target.deleteData(end, 1)
  }
  return { node: target, offset: end }
}

export function insertNewline(host: Element, at: Point): Point {
  const { parent, index } = splitPoint(at)
  const newline = new Text('\n')
  node<Element>(parent).insertBefore(newline, wrap<Node>(children(parent)[index] ?? NONE))
  const next = dom.nextSibling(newline[ID])
  if (!textFollows(newline[ID], host[ID])) {
    const placeholder = new Text('\n')
    node<Element>(parent).insertBefore(placeholder, wrap<Node>(next))
    return point(placeholder[ID], 0)
  }
  return next !== NONE && isText(next) ? point(next, 0) : point(parent, indexIn(newline[ID]) + 1)
}

export function insertLineBreak(host: Element, at: Point): Point {
  const hostId = host[ID]
  const atId = at.node[ID]
  let parent: number
  let ref: number
  if (isText(atId)) {
    const length = dom.data(atId).length
    parent = dom.parent(atId)
    if (at.offset === 0) ref = atId
    else if (at.offset >= length) ref = dom.nextSibling(atId)
    else ref = node<Text>(atId).splitText(at.offset)[ID]
  } else {
    parent = atId
    ref = children(atId)[at.offset] ?? NONE
  }
  const br = createElement('br')
  node<Element>(parent).insertBefore(br, wrap<Node>(ref))
  if (!contentAfter(br[ID], hostId)) node<Element>(parent).insertBefore(createElement('br'), wrap<Node>(ref))
  const next = dom.nextSibling(br[ID])
  return next !== NONE && isText(next) ? point(next, 0) : point(parent, indexIn(br[ID]) + 1)
}

export function insertParagraph(host: Element, at: Point): Point {
  const hostId = host[ID]
  const block = blockOf(at.node[ID], hostId)
  if (block !== hostId && SPLITS.has(local(block)) && editableElement(block)) return splitBlock(block, at)
  return splitRun(block, at)
}

function splitPoint(at: Point): { parent: number; index: number } {
  const id = at.node[ID]
  if (!isText(id)) return { parent: id, index: at.offset }
  const length = dom.data(id).length
  if (at.offset <= 0) return { parent: dom.parent(id), index: indexIn(id) }
  if (at.offset >= length) return { parent: dom.parent(id), index: indexIn(id) + 1 }
  const tail = node<Text>(id).splitText(at.offset)
  return { parent: dom.parent(id), index: indexIn(tail[ID]) }
}

function splitUpTo(level: number, at: Point): number {
  let { parent, index } = splitPoint(at)
  while (parent !== level) {
    const up = dom.parent(parent)
    const place = indexIn(parent)
    const kids = [...children(parent)]
    if (index > 0 && index < kids.length) {
      const copy = cloneOf(node(parent), false) as Element
      for (const child of kids.slice(index)) copy.append(node(child))
      node<Element>(up).insertBefore(copy, wrap<Node>(dom.nextSibling(parent)))
    }
    index = index === 0 ? place : place + 1
    parent = up
  }
  return index
}

function visibleIn(ids: ArrayLike<number>): boolean {
  for (let i = 0; i < ids.length; i++) if (visible(ids[i]!)) return true
  return false
}

function splitBlock(block: number, at: Point): Point {
  const cut = splitUpTo(block, at)
  const kids = [...children(block)]
  const before = visibleIn(kids.slice(0, cut))
  const ahead = visibleIn(kids.slice(cut))
  if (!before && ahead) {
    const empty = cloneOf(node(block), false) as Element
    empty.append(createElement('br'))
    node<Element>(dom.parent(block)).insertBefore(empty, node(block))
    return startOf(kids[cut]!)
  }
  const fresh = !ahead && HEADING.test(local(block)) ? createElement('div') : (cloneOf(node(block), false) as Element)
  if (ahead) for (const child of kids.slice(cut)) fresh.append(node(child))
  node<Element>(dom.parent(block)).insertBefore(fresh, wrap<Node>(dom.nextSibling(block)))
  fill(block)
  return fill(fresh[ID]) ?? startOf(fresh[ID])
}

function splitRun(level: number, at: Point): Point {
  const cut = splitUpTo(level, at)
  const kids = [...children(level)]
  let start = cut
  while (start > 0 && !isBlock(kids[start - 1]!)) start--
  let end = cut
  while (end < kids.length && !isBlock(kids[end]!)) end++
  const before = visibleIn(kids.slice(start, cut))
  const ahead = visibleIn(kids.slice(cut, end))
  const div = createElement('div')
  if (!before && ahead) {
    div.append(createElement('br'))
    node<Element>(level).insertBefore(div, wrap<Node>(kids[start] ?? NONE))
    return startOf(kids[cut]!)
  }
  if (ahead) for (const child of kids.slice(cut, end)) div.append(node(child))
  node<Element>(level).insertBefore(div, wrap<Node>(kids[end] ?? NONE))
  return fill(div[ID]) ?? startOf(div[ID])
}

function mergeTexts(left: number, right: number): Point {
  const keep = node<Text>(left)
  const at = keep.data.length
  keep.appendData(dom.data(right))
  node<Text>(right).remove()
  return { node: keep, offset: at }
}

function removeEmpty(id: number, host: number): void {
  let at = id
  while (at !== host && at !== NONE && enterable(at) && !visible(at) && !hasBreak(at)) {
    const up = dom.parent(at)
    node<Element>(at).remove()
    at = up
  }
}

function join(host: number, into: Point, moved: readonly number[], emptied: number): Point {
  const parent = into.node[ID]
  const ref = children(parent)[into.offset] ?? NONE
  const before = ref === NONE ? dom.lastChild(parent) : dom.previousSibling(ref)
  const carried = visibleIn(moved) ? moved : []
  if (carried.length && before !== NONE && local(before) === 'br' && !visible(blockOf(parent, host))) node<Element>(before).remove()
  const target = node<Element>(parent)
  const reference = wrap<Node>(ref)
  for (const child of carried) target.insertBefore(node(child), reference)
  if (emptied !== NONE) {
    const outer = dom.parent(emptied)
    node<Element>(emptied).remove()
    removeEmpty(outer, host)
  } else {
    for (const child of moved) if (!carried.includes(child) && dom.parent(child) !== NONE) node<Element>(child).remove()
  }
  const first = carried[0]
  if (first === undefined) {
    const kids = children(parent)
    const last = kids.length ? kids[kids.length - 1]! : NONE
    return settle(host, last !== NONE && local(last) !== 'br' ? endOf(last) : point(parent, kids.length))
  }
  const previous = dom.previousSibling(first)
  if (previous !== NONE && isText(previous) && isText(first)) return mergeTexts(previous, first)
  return previous !== NONE && isText(previous) ? point(previous, dom.data(previous).length) : startOf(first)
}

function joinable(block: number, host: number): boolean {
  return block !== host && !SEALED.has(local(block)) && editableElement(block)
}

function innermost(block: number, last: boolean): number {
  let at = block
  for (;;) {
    const kids = children(at)
    const edge = kids.length ? kids[last ? kids.length - 1 : 0]! : NONE
    if (edge === NONE || !isBlock(edge)) return at
    if (!joinable(edge, NONE)) return NONE
    at = edge
  }
}

function endInside(block: number): Point {
  return point(block, children(block).length)
}

function outOfInlines(at: Point, block: number): Point {
  let id = at.node[ID]
  let offset = at.offset
  if (isText(id)) {
    offset = indexIn(id) + (offset > 0 ? 1 : 0)
    id = dom.parent(id)
  }
  while (id !== block && id !== NONE && !isBlock(id) && offset >= children(id).length) {
    offset = indexIn(id) + 1
    id = dom.parent(id)
  }
  return point(id, offset)
}

export function deleteSpan(host: Element, start: Point, end: Point): Point {
  const hostId = host[ID]
  const startBlock = blockOf(start.node[ID], hostId)
  const endBlock = blockOf(end.node[ID], hostId)
  const range = new Range()
  range.setStart(start.node, start.offset)
  range.setEnd(end.node, end.offset)
  range.deleteContents()
  const kept = dom.parent(start.node[ID]) !== NONE || start.node[ID] === hostId
  const at: Point = kept ? { node: start.node, offset: Math.min(start.offset, length(start.node[ID])) } : { node: range.startContainer, offset: range.startOffset }
  if (endBlock !== startBlock && dom.parent(endBlock) !== NONE && contains(hostId, endBlock) && !contains(endBlock, startBlock)
    && joinable(endBlock, hostId) && !SEALED.has(local(startBlock))) {
    return join(hostId, outOfInlines(at, startBlock), [...children(endBlock)], endBlock)
  }
  return settle(hostId, at)
}

function settle(host: number, at: Point): Point {
  let id = at.node[ID]
  let offset = at.offset
  if (isText(id) && dom.data(id).length === 0) {
    const parent = dom.parent(id)
    offset = indexIn(id)
    node<Text>(id).remove()
    id = parent
    const kept = pruneEmpty(id, host)
    if (kept !== id) {
      id = kept
      offset = 0
    }
  }
  return fill(blockOf(id, host)) ?? besideText(id, offset)
}

function besideText(id: number, offset: number): Point {
  if (isText(id)) return point(id, offset)
  const kids = children(id)
  const before = offset > 0 ? kids[offset - 1]! : NONE
  if (before !== NONE && isText(before)) return point(before, dom.data(before).length)
  const after = kids[offset] ?? NONE
  return after !== NONE && isText(after) ? point(after, 0) : point(id, offset)
}

function run(level: number, from: number): number[] {
  const kids = [...children(level)]
  const out: number[] = []
  for (let i = from; i < kids.length && !isBlock(kids[i]!); i++) out.push(kids[i]!)
  return out
}

export function deletion(host: Element, at: Point, forward: boolean): Deletion {
  const hostId = host[ID]
  const caret: Deletion = { span: { start: at, end: at }, apply: null }
  let id = at.node[ID]
  let offset = at.offset
  if (isText(id)) {
    const units = deletionLength(dom.data(id), offset, forward)
    if (units) return characters(hostId, id, forward ? offset : offset - units, units)
    offset = indexIn(id) + (forward ? 1 : 0)
    id = dom.parent(id)
  }
  for (;;) {
    const kids = children(id)
    const next = forward ? (kids[offset] ?? NONE) : (offset > 0 ? kids[offset - 1]! : NONE)
    if (next === NONE) {
      if (id === hostId) return caret
      if (isBlock(id)) return forward ? leaveForward(hostId, id, at) : leaveBackward(hostId, id, at)
      offset = indexIn(id) + (forward ? 1 : 0)
      id = dom.parent(id)
      continue
    }
    if (isText(next)) {
      const data = dom.data(next)
      if (!data.length) {
        offset += forward ? 1 : -1
        continue
      }
      const units = deletionLength(data, forward ? 0 : data.length, forward)
      return characters(hostId, next, forward ? 0 : data.length - units, units)
    }
    if (isBlock(next)) {
      if (!joinable(next, hostId) || SEALED.has(local(blockOf(id, hostId)))) return caret
      if (forward) {
        const later = innermost(next, false)
        if (later === NONE) return caret
        return joining(hostId, at, point(id, offset), [...children(later)], later, point(later, 0))
      }
      const earlier = innermost(next, true)
      const moved = run(id, offset)
      if (earlier === NONE || !moved.length) return caret
      return joining(hostId, endOf(earlier), endInside(earlier), moved, NONE, boundary(moved[0]!))
    }
    if (!enterable(next)) {
      const index = children(id).indexOf(next)
      return {
        span: { start: point(id, index), end: point(id, index + 1) },
        apply: () => {
          node<Element>(next).remove()
          return settle(hostId, point(id, index))
        },
      }
    }
    id = next
    offset = forward ? 0 : children(next).length
  }
}

function leaveBackward(host: number, block: number, at: Point): Deletion {
  const caret: Deletion = { span: { start: at, end: at }, apply: null }
  if (!joinable(block, host)) return caret
  const previous = dom.previousSibling(block)
  if (previous === NONE || (!isText(previous) && !enterable(previous) && local(previous) !== 'br')) return caret
  if (isBlock(previous)) {
    const earlier = innermost(previous, true)
    if (earlier === NONE || !joinable(earlier, host)) return caret
    return joining(host, endOf(earlier), endInside(earlier), [...children(block)], block, point(block, 0))
  }
  return joining(host, endOf(previous), point(dom.parent(block), indexIn(block)), [...children(block)], block, point(block, 0))
}

function leaveForward(host: number, block: number, at: Point): Deletion {
  const caret: Deletion = { span: { start: at, end: at }, apply: null }
  if (!joinable(block, host)) return caret
  const next = dom.nextSibling(block)
  if (next === NONE) return caret
  if (isBlock(next)) {
    const later = joinable(next, host) ? innermost(next, false) : NONE
    if (later === NONE) return caret
    return joining(host, at, endInside(block), [...children(later)], later, point(later, 0))
  }
  return joining(host, at, endInside(block), run(dom.parent(block), indexIn(next)), NONE, boundary(next))
}

function joining(host: number, start: Point, into: Point, moved: readonly number[], emptied: number, end: Point): Deletion {
  return { span: { start, end }, apply: () => join(host, into, moved, emptied) }
}

function characters(host: number, text: number, from: number, units: number): Deletion {
  return {
    span: { start: point(text, from), end: point(text, from + units) },
    apply: () => {
      node<Text>(text).deleteData(from, units)
      return settle(host, point(text, from))
    },
  }
}
