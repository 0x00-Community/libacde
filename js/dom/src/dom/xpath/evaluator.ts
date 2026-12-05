import { DOMException } from '../../core/exception'
import { constants, illegal, KEY, report, tag } from '../../core/host'
import { NONE, NodeType } from '../../native'
import { Attr, attrFor, type Element } from '../element'
import { inHtmlDocument } from '../namespaces'
import { Node } from '../node'
import { ID, inner, mutationVersion, wrap } from '../realm'
import { compile, ordered, type Program } from './evaluate'
import { Env, firstInOrder, NodeSet, XAttr, type XNode } from './model'
import { parse, type Resolve, XPathError } from './syntax'
import { toBoolean, toNumber, toString, type Value } from './values'

const ANY_TYPE = 0
const NUMBER_TYPE = 1
const STRING_TYPE = 2
const BOOLEAN_TYPE = 3
const UNORDERED_NODE_ITERATOR_TYPE = 4
const ORDERED_NODE_ITERATOR_TYPE = 5
const UNORDERED_NODE_SNAPSHOT_TYPE = 6
const ORDERED_NODE_SNAPSHOT_TYPE = 7
const ANY_UNORDERED_NODE_TYPE = 8
const FIRST_ORDERED_NODE_TYPE = 9

type Item = Node | Attr

function failed(what: string, error: unknown): unknown {
  if (error instanceof XPathError) return new DOMException(`Failed to execute ${what}: ${error.message}`, error.kind)
  return error
}

function missing(what: string, required: number, present: number): TypeError {
  return new TypeError(`Failed to execute ${what}: ${required} argument${required === 1 ? '' : 's'} required, but only ${present} present.`)
}

function nullableString(value: unknown): string | null {
  return value === null || value === undefined ? null : String(value)
}

function lookup(call: () => unknown): string | null {
  try {
    return nullableString(call())
  } catch (error) {
    report(error)
    return null
  }
}

function resolverOf(resolver: unknown, what: string, position: number): Resolve | null {
  if (resolver === null || resolver === undefined) return null
  if (typeof resolver === 'function') return (prefix) => lookup(() => Reflect.apply(resolver, undefined, [prefix]))
  if (typeof resolver !== 'object') throw new TypeError(`Failed to execute ${what}: parameter ${position} is not of type 'Object'.`)
  return (prefix) => lookup(() => {
    const method = (resolver as { lookupNamespaceURI?: unknown }).lookupNamespaceURI
    return typeof method === 'function' ? Reflect.apply(method, resolver, [prefix]) : null
  })
}

const CACHE_LIMIT = 64
const programs = new Map<string, Program>()

function programOf(source: string, resolve: Resolve | null): Program {
  if (resolve) return compile(parse(source, resolve))
  let program = programs.get(source)
  if (program) {
    programs.delete(source)
    programs.set(source, program)
    return program
  }
  program = compile(parse(source, null))
  if (programs.size >= CACHE_LIMIT) programs.delete(programs.keys().next().value!)
  programs.set(source, program)
  return program
}

function contextOf(node: unknown, what: string, position: number): { env: Env; node: XNode } {
  if (node instanceof Attr) {
    const owner = inner(node, 'ownerElement') as Element | null
    const namespace = inner(node, 'namespaceURI') as string | null
    const local = inner(node, 'localName') as string
    if (owner) {
      const id = owner[ID]
      const env = new Env(inHtmlDocument(id))
      const attr = env.attributeOf(id, namespace, local)
      if (attr) return { env, node: attr }
    }
    const env = new Env(false)
    return { env, node: new XAttr(NONE, 0, namespace, inner(node, 'prefix') as string | null, local, inner(node, 'value') as string, node) }
  }
  if (!(node instanceof Node)) throw new TypeError(`Failed to execute ${what}: parameter ${position} is not of type 'Node'.`)
  const type = inner(node, 'nodeType') as number
  if (type === NodeType.DocumentType || type === NodeType.DocumentFragment) {
    throw new DOMException(`Failed to execute ${what}: The node provided is '${inner(node, 'nodeName') as string}', which is not a valid context node type.`, 'NotSupportedError')
  }
  const id = node[ID]
  return { env: new Env(inHtmlDocument(id)), node: id }
}

function itemOf(node: XNode): Item {
  if (typeof node === 'number') return wrap<Node>(node)!
  if (node.detached) return node.detached as Attr
  return attrFor(wrap<Element>(node.owner)!, node.namespace ?? '', node.prefix ?? '', node.local)
}

function resultType(type: unknown): number {
  const n = Number(type)
  return Number.isFinite(n) ? Math.trunc(n) & 0xffff : 0
}

let createResult: (env: Env, value: Value, type: number, context: object, what: string) => XPathResult

export class XPathResult {
  #type = ANY_TYPE
  #primitive: number | string | boolean = 0
  #single: Item | null = null
  #snapshot: Item[] = []
  #iterated: XNode[] = []
  #position = 0
  #version = 0
  #context: object | null = null

  constructor(token?: unknown) {
    illegal(token)
  }

  static {
    createResult = (env, value, type, context, what) => {
      const result = new XPathResult(KEY)
      if (type === ANY_TYPE || type > FIRST_ORDERED_NODE_TYPE) {
        type = typeof value === 'number' ? NUMBER_TYPE : typeof value === 'string' ? STRING_TYPE : typeof value === 'boolean' ? BOOLEAN_TYPE : UNORDERED_NODE_ITERATOR_TYPE
      }
      result.#type = type
      switch (type) {
        case NUMBER_TYPE:
          result.#primitive = toNumber(value)
          return result
        case STRING_TYPE:
          result.#primitive = toString(value)
          return result
        case BOOLEAN_TYPE:
          result.#primitive = toBoolean(value)
          return result
      }
      if (!(value instanceof NodeSet)) throw new TypeError(`Failed to execute ${what}: The result is not a node set, and therefore cannot be converted to the desired type.`)
      if (type === ANY_UNORDERED_NODE_TYPE || type === FIRST_ORDERED_NODE_TYPE) {
        const first = firstInOrder(value)
        result.#single = first === null ? null : itemOf(first)
        return result
      }
      const nodes = ordered(env, value).nodes
      if (type === UNORDERED_NODE_SNAPSHOT_TYPE || type === ORDERED_NODE_SNAPSHOT_TYPE) {
        const items: Item[] = new Array(nodes.length)
        for (let i = 0; i < nodes.length; i++) items[i] = itemOf(nodes[i]!)
        result.#snapshot = items
        return result
      }
      result.#iterated = nodes
      result.#version = mutationVersion
      result.#context = context
      return result
    }
  }

  get resultType(): number {
    return this.#type
  }

  get numberValue(): number {
    if (this.#type !== NUMBER_TYPE) throw new TypeError("Failed to read the 'numberValue' property from 'XPathResult': The result type is not a number.")
    return this.#primitive as number
  }

  get stringValue(): string {
    if (this.#type !== STRING_TYPE) throw new TypeError("Failed to read the 'stringValue' property from 'XPathResult': The result type is not a string.")
    return this.#primitive as string
  }

  get booleanValue(): boolean {
    if (this.#type !== BOOLEAN_TYPE) throw new TypeError("Failed to read the 'booleanValue' property from 'XPathResult': The result type is not a boolean.")
    return this.#primitive as boolean
  }

  get singleNodeValue(): Item | null {
    if (this.#type !== ANY_UNORDERED_NODE_TYPE && this.#type !== FIRST_ORDERED_NODE_TYPE) throw new TypeError("Failed to read the 'singleNodeValue' property from 'XPathResult': The result type is not a single node.")
    return this.#single
  }

  get invalidIteratorState(): boolean {
    return this.#iterator() && this.#version !== mutationVersion
  }

  get snapshotLength(): number {
    if (!this.#snapshotType()) throw new TypeError("Failed to read the 'snapshotLength' property from 'XPathResult': The result type is not a snapshot.")
    return this.#snapshot.length
  }

  iterateNext(): Item | null {
    if (!this.#iterator()) throw new TypeError("Failed to execute 'iterateNext' on 'XPathResult': The result type is not an iterator.")
    if (this.#version !== mutationVersion) throw new DOMException("Failed to execute 'iterateNext' on 'XPathResult': The document has mutated since the result was returned.", 'InvalidStateError')
    if (this.#position >= this.#iterated.length) {
      this.#context = null
      return null
    }
    return itemOf(this.#iterated[this.#position++]!)
  }

  snapshotItem(index: number): Item | null {
    if (!this.#snapshotType()) throw new TypeError("Failed to execute 'snapshotItem' on 'XPathResult': The result type is not a snapshot.")
    return this.#snapshot[Number(index) >>> 0] ?? null
  }

  #iterator(): boolean {
    return this.#type === UNORDERED_NODE_ITERATOR_TYPE || this.#type === ORDERED_NODE_ITERATOR_TYPE
  }

  #snapshotType(): boolean {
    return this.#type === UNORDERED_NODE_SNAPSHOT_TYPE || this.#type === ORDERED_NODE_SNAPSHOT_TYPE
  }
}
constants(XPathResult, {
  ANY_TYPE, NUMBER_TYPE, STRING_TYPE, BOOLEAN_TYPE, UNORDERED_NODE_ITERATOR_TYPE, ORDERED_NODE_ITERATOR_TYPE, UNORDERED_NODE_SNAPSHOT_TYPE,
  ORDERED_NODE_SNAPSHOT_TYPE, ANY_UNORDERED_NODE_TYPE, FIRST_ORDERED_NODE_TYPE,
})
tag(XPathResult)

function run(program: Program, contextNode: unknown, type: unknown, what: string, position: number): XPathResult {
  const { env, node } = contextOf(contextNode, what, position)
  const wanted = resultType(type)
  let value: Value
  try {
    value = program.run(env, node)
  } catch (error) {
    throw failed(what, error)
  }
  return createResult(env, value, wanted, contextNode as object, what)
}

let createExpressionObject: (program: Program) => XPathExpression

export class XPathExpression {
  #program: Program | null = null

  constructor(token?: unknown) {
    illegal(token)
  }

  static {
    createExpressionObject = (program) => {
      const expression = new XPathExpression(KEY)
      expression.#program = program
      return expression
    }
  }

  evaluate(contextNode: Node, type: number = ANY_TYPE, result: XPathResult | null = null): XPathResult {
    if (arguments.length < 1) throw missing("'evaluate' on 'XPathExpression'", 1, 0)
    void result
    return run(this.#program!, contextNode, type, "'evaluate' on 'XPathExpression'", 1)
  }
}
tag(XPathExpression)

export function createExpression(what: string, expression: unknown, resolver: unknown): XPathExpression {
  const resolve = resolverOf(resolver, what, 2)
  try {
    return createExpressionObject(programOf(String(expression), resolve))
  } catch (error) {
    throw failed(what, error)
  }
}

export function evaluate(what: string, expression: unknown, contextNode: unknown, resolver: unknown, type: unknown): XPathResult {
  const resolve = resolverOf(resolver, what, 3)
  let program: Program
  try {
    program = programOf(String(expression), resolve)
  } catch (error) {
    throw failed(what, error)
  }
  return run(program, contextNode, type, what, 2)
}

export function createNSResolver(what: string, nodeResolver: unknown): Node {
  if (!(nodeResolver instanceof Node)) throw new TypeError(`Failed to execute ${what}: parameter 1 is not of type 'Node'.`)
  return nodeResolver
}

export function xpathArguments(what: string, required: number, present: number): void {
  if (present < required) throw missing(what, required, present)
}

export class XPathEvaluator {
  createExpression(expression: string, resolver: unknown = null): XPathExpression {
    xpathArguments("'createExpression' on 'XPathEvaluator'", 1, arguments.length)
    return createExpression("'createExpression' on 'XPathEvaluator'", expression, resolver)
  }

  createNSResolver(nodeResolver: Node): Node {
    xpathArguments("'createNSResolver' on 'XPathEvaluator'", 1, arguments.length)
    return createNSResolver("'createNSResolver' on 'XPathEvaluator'", nodeResolver)
  }

  evaluate(expression: string, contextNode: Node, resolver: unknown = null, type: number = ANY_TYPE, result: XPathResult | null = null): XPathResult {
    xpathArguments("'evaluate' on 'XPathEvaluator'", 2, arguments.length)
    void result
    return evaluate("'evaluate' on 'XPathEvaluator'", expression, contextNode, resolver, type)
  }
}
tag(XPathEvaluator)
