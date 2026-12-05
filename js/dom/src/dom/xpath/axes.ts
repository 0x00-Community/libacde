import { NONE, NodeType, Ns } from '../../native'
import { documents, HTML_NS, namespaceOf } from '../namespaces'
import { dom } from '../realm'
import { asciiLower, type Env, Order, type XAttr, type XNode } from './model'
import { type Axis, type NodeTest, REVERSE_AXES } from './syntax'

type MatchId = (env: Env, id: number, type: NodeType) => boolean
type MatchAttr = (env: Env, attr: XAttr) => boolean
type Bulk = (env: Env, root: number) => Uint32Array | null

export interface AxisPlan {
  readonly axis: Axis
  readonly test: NodeTest
  readonly reverse: boolean
  readonly elementOnly: boolean
  readonly typed: boolean
  readonly matchId: MatchId
  readonly matchAttr: MatchAttr
  readonly bulk: Bulk
  readonly elements: boolean
  readonly singleOrder: Order
}

const always = () => true
const never = () => false
const noBulk: Bulk = () => null

function isElement(type: NodeType): boolean {
  return type === NodeType.Element
}

function elementName(namespace: string | null, local: string): (env: Env, id: number) => boolean {
  if (local === '*') {
    if (namespace === null || namespace === '') return always
    return (_env, id) => namespaceOf(id) === namespace
  }
  const lower = asciiLower(local)
  return (env, id) => {
    const name = dom.localName(id)
    if (env.html) {
      if (dom.namespace(id) === Ns.Html) return (name === lower || asciiLower(name) === lower) && (namespace === null || namespace === HTML_NS)
      return namespace !== null && name === local && namespaceOf(id) === namespace
    }
    return name === local && namespaceOf(id) === namespace
  }
}

function elementBulk(namespace: string | null, local: string): Bulk {
  if (local === '*') {
    if (namespace === null || namespace === '') return (_env, root) => dom.querySelectorAll(root, '*')
    return (_env, root) => dom.getElementsByTagNameNS(root, namespace, '*')
  }
  const lower = asciiLower(local)
  return (env, root) => {
    if (env.html) {
      if (namespace === null || namespace === HTML_NS) return documents.xml || documents.mixedCase ? null : dom.getElementsByTagNameNS(root, HTML_NS, lower)
      if (namespace === '') return new Uint32Array(0)
      return dom.getElementsByTagNameNS(root, namespace, local)
    }
    if (namespace === '') return new Uint32Array(0)
    return dom.getElementsByTagNameNS(root, namespace ?? '', local)
  }
}

function attributeName(namespace: string | null, local: string): MatchAttr {
  if (local === '*') {
    if (namespace === null || namespace === '') return always
    return (_env, attr) => attr.namespace === namespace
  }
  const lower = asciiLower(local)
  return (env, attr) => (namespace === null && attr.namespace === null && env.htmlOwner(attr) ? attr.local === lower : attr.local === local && attr.namespace === namespace)
}

export function planAxis(axis: Axis, test: NodeTest): AxisPlan {
  let matchId: MatchId = always
  let matchAttr: MatchAttr = never
  let elementOnly = false
  let typed = true
  let bulk = noBulk
  switch (test.kind) {
    case 'node':
      typed = false
      matchAttr = always
      break
    case 'text':
      matchId = (_env, _id, type) => type === NodeType.Text || type === NodeType.CDataSection
      break
    case 'comment':
      matchId = (_env, _id, type) => type === NodeType.Comment
      break
    case 'pi': {
      const target = test.target
      matchId = target === null
        ? (_env, _id, type) => type === NodeType.ProcessingInstruction
        : (_env, id, type) => type === NodeType.ProcessingInstruction && dom.processingInstructionTarget(id) === target
      break
    }
    case 'name': {
      if (axis === 'attribute') {
        matchAttr = attributeName(test.namespace, test.local)
        break
      }
      const name = elementName(test.namespace, test.local)
      matchId = (env, id, type) => isElement(type) && name(env, id)
      elementOnly = true
      bulk = elementBulk(test.namespace, test.local)
      break
    }
  }
  const flat = axis === 'child' || axis === 'attribute' || axis === 'self' || axis === 'parent' || axis === 'following-sibling' || axis === 'preceding-sibling'
  return {
    axis, test, reverse: REVERSE_AXES.has(axis), elementOnly, typed, matchId, matchAttr, bulk,
    elements: elementOnly || axis === 'attribute', singleOrder: flat ? Order.Flat : Order.Sorted,
  }
}

function matchNode(env: Env, node: XNode, plan: AxisPlan): boolean {
  if (typeof node !== 'number') return plan.test.kind === 'node'
  return plan.matchId(env, node, plan.typed ? dom.nodeType(node) : NodeType.Element)
}

function container(type: NodeType): boolean {
  return type === NodeType.Element || type === NodeType.Document || type === NodeType.DocumentFragment
}

function pushChildren(stack: number[], id: number): void {
  const children = dom.childNodes(id)
  for (let i = children.length - 1; i >= 0; i--) stack.push(children[i]!)
}

function descendants(env: Env, root: number, plan: AxisPlan, out: XNode[], rootType: NodeType = dom.nodeType(root)): void {
  if (!container(rootType)) return
  if (plan.elementOnly) {
    const exact = plan.bulk(env, root)
    if (exact) {
      for (let i = 0; i < exact.length; i++) out.push(exact[i]!)
      return
    }
    const all = dom.querySelectorAll(root, '*')
    for (let i = 0; i < all.length; i++) if (plan.matchId(env, all[i]!, NodeType.Element)) out.push(all[i]!)
    return
  }
  const stack: number[] = []
  pushChildren(stack, root)
  while (stack.length) {
    const id = stack.pop()!
    const type = dom.nodeType(id)
    if (plan.matchId(env, id, type)) out.push(id)
    if (type === NodeType.Element) pushChildren(stack, id)
  }
}

function subtree(env: Env, id: number, plan: AxisPlan, out: XNode[]): void {
  const type = dom.nodeType(id)
  if (plan.matchId(env, id, type)) out.push(id)
  if (container(type)) descendants(env, id, plan, out, type)
}

function siblings(id: number): [Uint32Array, number] | null {
  const parent = dom.parent(id)
  if (parent === NONE) return null
  const list = dom.childNodes(parent)
  return [list, list.indexOf(id)]
}

function ancestorsOf(env: Env, node: XNode, plan: AxisPlan, out: XNode[]): void {
  let list: ArrayLike<number>
  if (typeof node === 'number') list = dom.ancestors(node)
  else if (node.owner === NONE) return
  else {
    const above = dom.ancestors(node.owner)
    const all = new Uint32Array(above.length + 1)
    all[0] = node.owner
    all.set(above, 1)
    list = all
  }
  const last = list.length - 1
  for (let i = 0; i <= last; i++) {
    const id = list[i]!
    const type = i < last || !plan.typed ? NodeType.Element : dom.nodeType(id)
    if (plan.matchId(env, id, type)) out.push(id)
  }
}

export function axisNodes(env: Env, node: XNode, plan: AxisPlan, element: boolean): XNode[] {
  const out: XNode[] = []
  switch (plan.axis) {
    case 'self':
      if (matchNode(env, node, plan)) out.push(node)
      return out
    case 'parent': {
      const parent = typeof node === 'number' ? dom.parent(node) : node.owner
      if (parent !== NONE && matchNode(env, parent, plan)) out.push(parent)
      return out
    }
    case 'ancestor':
      ancestorsOf(env, node, plan, out)
      return out
    case 'ancestor-or-self':
      if (matchNode(env, node, plan)) out.push(node)
      ancestorsOf(env, node, plan, out)
      return out
    case 'child': {
      if (typeof node !== 'number') return out
      if (plan.elementOnly) {
        const children = dom.children(node)
        for (let i = 0; i < children.length; i++) if (plan.matchId(env, children[i]!, NodeType.Element)) out.push(children[i]!)
        return out
      }
      const children = dom.childNodes(node)
      for (let i = 0; i < children.length; i++) {
        const id = children[i]!
        if (plan.matchId(env, id, plan.typed ? dom.nodeType(id) : NodeType.Element)) out.push(id)
      }
      return out
    }
    case 'descendant':
      if (typeof node === 'number') descendants(env, node, plan, out)
      return out
    case 'descendant-or-self':
      if (typeof node !== 'number') {
        if (plan.test.kind === 'node') out.push(node)
        return out
      }
      subtree(env, node, plan, out)
      return out
    case 'following-sibling':
    case 'preceding-sibling': {
      if (typeof node !== 'number') return out
      const found = siblings(node)
      if (!found) return out
      const [list, at] = found
      const forward = plan.axis === 'following-sibling'
      for (let i = forward ? at + 1 : at - 1; forward ? i < list.length : i >= 0; forward ? i++ : i--) {
        const id = list[i]!
        if (plan.matchId(env, id, plan.typed ? dom.nodeType(id) : NodeType.Element)) out.push(id)
      }
      return out
    }
    case 'following': {
      let start: number
      if (typeof node === 'number') start = node
      else {
        if (node.owner === NONE) return out
        start = node.owner
        descendants(env, start, plan, out)
      }
      for (let id = start, parent = dom.parent(id); parent !== NONE; id = parent, parent = dom.parent(id)) {
        const list = dom.childNodes(parent)
        for (let i = list.indexOf(id) + 1; i < list.length; i++) subtree(env, list[i]!, plan, out)
      }
      return out
    }
    case 'preceding': {
      const start = typeof node === 'number' ? node : node.owner
      if (start === NONE) return out
      const part: XNode[] = []
      for (let id = start, parent = dom.parent(id); parent !== NONE; id = parent, parent = dom.parent(id)) {
        const list = dom.childNodes(parent)
        for (let i = list.indexOf(id) - 1; i >= 0; i--) {
          part.length = 0
          subtree(env, list[i]!, plan, part)
          for (let k = part.length - 1; k >= 0; k--) out.push(part[k]!)
        }
      }
      return out
    }
    case 'attribute': {
      if (typeof node !== 'number' || (!element && dom.nodeType(node) !== NodeType.Element)) return out
      const attributes = env.attributes(node)
      for (let i = 0; i < attributes.length; i++) if (plan.matchAttr(env, attributes[i]!)) out.push(attributes[i]!)
      return out
    }
    case 'namespace':
      return out
  }
}
