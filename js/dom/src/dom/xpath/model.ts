import { NONE, NodeType, Ns } from '../../native'
import { namespaceOf, XMLNS_NS } from '../namespaces'
import { dom } from '../realm'

export class XAttr {
  constructor(
    readonly owner: number,
    readonly index: number,
    readonly namespace: string | null,
    readonly prefix: string | null,
    readonly local: string,
    readonly value: string,
    readonly detached: object | null = null,
  ) {}
}

export type XNode = number | XAttr

export const enum Order {
  Unknown,
  Sorted,
  Flat,
}

export class NodeSet {
  constructor(
    readonly nodes: XNode[],
    readonly order: Order,
    readonly elements: boolean,
  ) {}
}

export const EMPTY = new NodeSet([], Order.Flat, true)

export function asciiLower(text: string): string {
  return /[A-Z]/.test(text) ? text.replace(/[A-Z]+/g, (upper) => upper.toLowerCase()) : text
}

const SMALL_SORT = 8

export class Env {
  readonly #attributes = new Map<number, XAttr[]>()
  #index: Map<number, number> | null = null
  #indexAll = false
  #indexRoot = NONE
  #htmlOwnerId = NONE
  #htmlOwner = false
  elementContext = false

  constructor(readonly html: boolean) {}

  attributes(id: number): XAttr[] {
    let list = this.#attributes.get(id)
    if (list) return list
    const raw = dom.attributesNS(id)
    list = []
    if (raw.length) {
      for (let i = 0, k = 0; i < raw.length; i += 4, k++) {
        const namespace = raw[i]!
        if (namespace === XMLNS_NS) continue
        list.push(new XAttr(id, k, namespace || null, raw[i + 1] || null, raw[i + 2]!, raw[i + 3]!))
      }
    }
    this.#attributes.set(id, list)
    return list
  }

  htmlOwner(attr: XAttr): boolean {
    if (!this.html || attr.owner === NONE) return false
    if (attr.owner !== this.#htmlOwnerId) {
      this.#htmlOwnerId = attr.owner
      this.#htmlOwner = dom.namespace(attr.owner) === Ns.Html
    }
    return this.#htmlOwner
  }

  attributeOf(owner: number, namespace: string | null, local: string): XAttr | null {
    for (const attr of this.attributes(owner)) if (attr.namespace === namespace && attr.local === local) return attr
    return null
  }

  sort(nodes: XNode[], elements: boolean): XNode[] {
    if (nodes.length < 2) return nodes
    const seen = new Set<XNode>()
    const unique: XNode[] = []
    for (const node of nodes) {
      if (seen.has(node)) continue
      seen.add(node)
      unique.push(node)
    }
    if (unique.length < 2) return unique
    if (unique.length <= SMALL_SORT) return unique.sort(compareNodes)
    const index = this.#orderIndex(unique[0]!, elements)
    const keys = new Float64Array(unique.length)
    const subs = new Float64Array(unique.length)
    for (let i = 0; i < unique.length; i++) {
      const node = unique[i]!
      const key = index.get(typeof node === 'number' ? node : node.owner)
      if (key === undefined) return unique.sort(compareNodes)
      keys[i] = key
      subs[i] = typeof node === 'number' ? -1 : node.index
    }
    const order = Array.from(unique, (_, i) => i).sort((a, b) => keys[a]! - keys[b]! || subs[a]! - subs[b]!)
    return order.map((i) => unique[i]!)
  }

  #orderIndex(sample: XNode, elements: boolean): Map<number, number> {
    const root = treeRoot(typeof sample === 'number' ? sample : sample.owner)
    if (this.#index && this.#indexRoot === root && (this.#indexAll || elements)) return this.#index
    const index = new Map<number, number>()
    index.set(root, 0)
    if (elements) {
      const ids = dom.querySelectorAll(root, '*')
      for (let i = 0; i < ids.length; i++) index.set(ids[i]!, i + 1)
    } else {
      let n = 1
      const stack: number[] = []
      const push = (id: number) => {
        const children = dom.childNodes(id)
        for (let i = children.length - 1; i >= 0; i--) stack.push(children[i]!)
      }
      push(root)
      while (stack.length) {
        const id = stack.pop()!
        index.set(id, n++)
        if (dom.nodeType(id) === NodeType.Element) push(id)
      }
    }
    this.#index = index
    this.#indexAll = !elements
    this.#indexRoot = root
    return index
  }
}

export function compareNodes(a: XNode, b: XNode): number {
  if (a === b) return 0
  const an = typeof a === 'number' ? a : a.owner
  const bn = typeof b === 'number' ? b : b.owner
  if (an === bn) return (typeof a === 'number' ? -1 : a.index) - (typeof b === 'number' ? -1 : b.index)
  if (an === NONE || bn === NONE) return 0
  const position = dom.compareDocumentPosition(an, bn)
  return position & 4 ? -1 : position & 2 ? 1 : 0
}

export function treeRoot(id: number): number {
  const ancestors = dom.ancestors(id)
  return ancestors.length ? ancestors[ancestors.length - 1]! : id
}

export function rootOf(node: XNode): number {
  if (typeof node === 'number') return treeRoot(node)
  return node.owner === NONE ? NONE : treeRoot(node.owner)
}

export function stringValue(node: XNode): string {
  if (typeof node !== 'number') return node.value
  switch (dom.nodeType(node)) {
    case NodeType.Element:
    case NodeType.DocumentFragment:
      return dom.textContent(node)
    case NodeType.Document: {
      let text = ''
      const children = dom.children(node)
      for (let i = 0; i < children.length; i++) text += dom.textContent(children[i]!)
      return text
    }
    case NodeType.Text:
    case NodeType.CDataSection:
    case NodeType.Comment:
    case NodeType.ProcessingInstruction:
      return dom.data(node)
    default:
      return ''
  }
}

export function localNameOf(node: XNode): string {
  if (typeof node !== 'number') return node.local
  switch (dom.nodeType(node)) {
    case NodeType.Element:
      return dom.localName(node)
    case NodeType.ProcessingInstruction:
      return dom.processingInstructionTarget(node)
    default:
      return ''
  }
}

export function namespaceUriOf(node: XNode): string {
  if (typeof node !== 'number') return node.namespace ?? ''
  return dom.nodeType(node) === NodeType.Element ? (namespaceOf(node) ?? '') : ''
}

export function nameOf(node: XNode): string {
  if (typeof node !== 'number') return node.prefix === null ? node.local : `${node.prefix}:${node.local}`
  switch (dom.nodeType(node)) {
    case NodeType.Element: {
      const prefix = dom.prefix(node)
      const local = dom.localName(node)
      return prefix ? `${prefix}:${local}` : local
    }
    case NodeType.ProcessingInstruction:
      return dom.processingInstructionTarget(node)
    default:
      return ''
  }
}

export function firstInOrder(set: NodeSet): XNode | null {
  if (set.nodes.length === 0) return null
  if (set.order !== Order.Unknown || set.nodes.length === 1) return set.nodes[0]!
  let first = set.nodes[0]!
  for (let i = 1; i < set.nodes.length; i++) if (compareNodes(set.nodes[i]!, first) < 0) first = set.nodes[i]!
  return first
}
