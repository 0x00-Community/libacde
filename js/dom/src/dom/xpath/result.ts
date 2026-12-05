import { DOMException } from '../../core/exception'
import { constants, tag } from '../../core/host'
import { evaluate } from './evaluate'
import { isNodeSet, toBoolean, toNumber, toText, type Value } from './functions'
import { type XNode, inDocumentOrder, isNode } from './nodes'
import { type Expr, parse } from './parser'

const TYPES = {
  ANY_TYPE: 0, NUMBER_TYPE: 1, STRING_TYPE: 2, BOOLEAN_TYPE: 3, UNORDERED_NODE_ITERATOR_TYPE: 4, ORDERED_NODE_ITERATOR_TYPE: 5,
  UNORDERED_NODE_SNAPSHOT_TYPE: 6, ORDERED_NODE_SNAPSHOT_TYPE: 7, ANY_UNORDERED_NODE_TYPE: 8, FIRST_ORDERED_NODE_TYPE: 9,
} as const

const ITERATORS: ReadonlySet<number> = new Set([TYPES.UNORDERED_NODE_ITERATOR_TYPE, TYPES.ORDERED_NODE_ITERATOR_TYPE])
const SNAPSHOTS: ReadonlySet<number> = new Set([TYPES.UNORDERED_NODE_SNAPSHOT_TYPE, TYPES.ORDERED_NODE_SNAPSHOT_TYPE])
const SINGLE: ReadonlySet<number> = new Set([TYPES.ANY_UNORDERED_NODE_TYPE, TYPES.FIRST_ORDERED_NODE_TYPE])

function resolvedType(type: number, value: Value): number {
  if (type !== TYPES.ANY_TYPE) return type
  if (isNodeSet(value)) return TYPES.UNORDERED_NODE_ITERATOR_TYPE
  return typeof value === 'number' ? TYPES.NUMBER_TYPE : typeof value === 'string' ? TYPES.STRING_TYPE : TYPES.BOOLEAN_TYPE
}

export class XPathResult {
  readonly #type: number
  readonly #value: Value
  #next = 0

  constructor(type: number, value: Value) {
    this.#type = type
    this.#value = value
  }

  get resultType(): number {
    return this.#type
  }

  get invalidIteratorState(): boolean {
    return false
  }

  #wrong(what: string): TypeError {
    return new TypeError(`The result type is not ${what}.`)
  }

  get numberValue(): number {
    if (this.#type !== TYPES.NUMBER_TYPE) throw this.#wrong('a number')
    return toNumber(this.#value)
  }

  get stringValue(): string {
    if (this.#type !== TYPES.STRING_TYPE) throw this.#wrong('a string')
    return toText(this.#value)
  }

  get booleanValue(): boolean {
    if (this.#type !== TYPES.BOOLEAN_TYPE) throw this.#wrong('a boolean')
    return toBoolean(this.#value)
  }

  get #nodes(): readonly XNode[] {
    return this.#value as readonly XNode[]
  }

  get singleNodeValue(): XNode | null {
    if (!SINGLE.has(this.#type)) throw this.#wrong('a single node')
    return this.#nodes[0] ?? null
  }

  get snapshotLength(): number {
    if (!SNAPSHOTS.has(this.#type)) throw this.#wrong('a snapshot')
    return this.#nodes.length
  }

  snapshotItem(index: number): XNode | null {
    if (!SNAPSHOTS.has(this.#type)) throw this.#wrong('a snapshot')
    return this.#nodes[Number(index)] ?? null
  }

  iterateNext(): XNode | null {
    if (!ITERATORS.has(this.#type)) throw this.#wrong('an iterator')
    return this.#nodes[this.#next++] ?? null
  }
}

export class XPathExpression {
  readonly #expr: Expr

  constructor(expr: Expr) {
    this.#expr = expr
  }

  evaluate(contextNode: unknown, type = 0, _result: unknown = null): XPathResult {
    if (!isNode(contextNode)) throw new TypeError("Failed to execute 'evaluate' on 'XPathExpression': parameter 1 is not of type 'Node'.")
    const value = evaluate(this.#expr, { node: contextNode, position: 1, size: 1 })
    const resolved = resolvedType(Number(type), value)
    if (!Object.values(TYPES).includes(resolved as never)) throw new DOMException(`${type} is not an XPathResult type.`, 'NotSupportedError')
    const wantsNodes = resolved >= TYPES.UNORDERED_NODE_ITERATOR_TYPE
    if (wantsNodes && !isNodeSet(value)) throw new TypeError('The result is not a node set, and therefore cannot be converted to the desired type.')
    return new XPathResult(resolved, wantsNodes ? inDocumentOrder(value as readonly XNode[]) : value)
  }
}

export class XPathEvaluator {
  createExpression(expression: string, _resolver: unknown = null): XPathExpression {
    return new XPathExpression(parse(expression))
  }

  createNSResolver(nodeResolver: unknown): unknown {
    return nodeResolver
  }

  evaluate(expression: string, contextNode: unknown, resolver: unknown = null, type = 0, result: unknown = null): XPathResult {
    return this.createExpression(expression, resolver).evaluate(contextNode, type, result)
  }
}

tag(XPathResult)
tag(XPathExpression)
tag(XPathEvaluator)
constants(XPathResult, TYPES)
