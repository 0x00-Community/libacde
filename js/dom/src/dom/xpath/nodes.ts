export interface XNode {
  readonly nodeType: number
  readonly nodeName: string
  readonly localName?: string | null
  readonly prefix?: string | null
  readonly namespaceURI?: string | null
  readonly parentNode: XNode | null
  readonly childNodes: ArrayLike<XNode>
  readonly attributes?: ArrayLike<XNode> | null
  readonly ownerElement?: XNode | null
  readonly textContent: string | null
  readonly nodeValue: string | null
}

export const ELEMENT = 1
export const ATTRIBUTE = 2
const TEXT = 3
const CDATA = 4
export const COMMENT = 8
const DOCUMENT = 9
const FRAGMENT = 11
const HTML_NS = 'http://www.w3.org/1999/xhtml'

export const isNode = (value: unknown): value is XNode => typeof value === 'object' && value !== null && typeof (value as XNode).nodeType === 'number'
export const isText = (node: XNode): boolean => node.nodeType === TEXT || node.nodeType === CDATA

export function parentOf(node: XNode): XNode | null {
  return node.nodeType === ATTRIBUTE ? (node.ownerElement ?? null) : node.parentNode
}

export function rootOf(node: XNode): XNode {
  let top = node
  for (let up = parentOf(top); up; up = parentOf(top)) top = up
  return top
}

export function qualifiedName(node: XNode): string {
  if (node.nodeType !== ELEMENT && node.nodeType !== ATTRIBUTE) return node.nodeType === 7 ? node.nodeName : ''
  const local = node.localName ?? node.nodeName
  return node.prefix ? `${node.prefix}:${local}` : local
}

export function localNameOf(node: XNode): string {
  return node.nodeType === ELEMENT || node.nodeType === ATTRIBUTE ? (node.localName ?? node.nodeName) : node.nodeType === 7 ? node.nodeName : ''
}

export function matchesName(node: XNode, name: string): boolean {
  if (name === '*') return true
  if (name.endsWith(':*')) return node.prefix === name.slice(0, -2)
  const wanted = node.nodeType === ELEMENT && node.namespaceURI === HTML_NS ? name.toLowerCase() : name
  return qualifiedName(node) === wanted
}

export function stringValue(node: XNode): string {
  if (node.nodeType === ELEMENT || node.nodeType === FRAGMENT) return node.textContent ?? ''
  if (node.nodeType === DOCUMENT) return Array.from(node.childNodes, stringValue).join('')
  return node.nodeValue ?? ''
}

const children = (node: XNode): XNode[] => Array.from(node.childNodes)

export function attributesOf(node: XNode): XNode[] {
  if (node.nodeType !== ELEMENT || !node.attributes) return []
  return Array.from(node.attributes).filter((a) => a.nodeName !== 'xmlns' && !a.nodeName.startsWith('xmlns:'))
}

function descendants(node: XNode, out: XNode[]): XNode[] {
  for (const child of children(node)) {
    out.push(child)
    descendants(child, out)
  }
  return out
}

function ancestors(node: XNode): XNode[] {
  const out: XNode[] = []
  for (let up = parentOf(node); up; up = parentOf(up)) out.push(up)
  return out
}

function siblings(node: XNode, after: boolean): XNode[] {
  const parent = node.nodeType === ATTRIBUTE ? null : node.parentNode
  if (!parent) return []
  const all = children(parent)
  const at = all.indexOf(node)
  return after ? all.slice(at + 1) : all.slice(0, at).reverse()
}

export const AXES: Readonly<Record<string, (node: XNode) => XNode[]>> = {
  child: children,
  descendant: (node) => descendants(node, []),
  'descendant-or-self': (node) => descendants(node, [node]),
  self: (node) => [node],
  parent: (node) => {
    const up = parentOf(node)
    return up ? [up] : []
  },
  ancestor: ancestors,
  'ancestor-or-self': (node) => [node, ...ancestors(node)],
  attribute: attributesOf,
  'following-sibling': (node) => siblings(node, true),
  'preceding-sibling': (node) => siblings(node, false),
}

export const REVERSE_AXES: ReadonlySet<string> = new Set(['parent', 'ancestor', 'ancestor-or-self', 'preceding-sibling'])

function orderKey(node: XNode, keys: Map<XNode, number[]>): number[] {
  const known = keys.get(node)
  if (known) return known
  const parent = parentOf(node)
  const key = !parent
    ? []
    : node.nodeType === ATTRIBUTE
      ? [...orderKey(parent, keys), -1, attributesOf(parent).indexOf(node)]
      : [...orderKey(parent, keys), Array.prototype.indexOf.call(parent.childNodes, node)]
  keys.set(node, key)
  return key
}

function compareKeys(a: number[], b: number[]): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i]! - b[i]!
  return a.length - b.length
}

export function inDocumentOrder(nodes: Iterable<XNode>): XNode[] {
  const keys = new Map<XNode, number[]>()
  return [...new Set(nodes)].sort((a, b) => compareKeys(orderKey(a, keys), orderKey(b, keys)))
}
