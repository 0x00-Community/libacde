import { type XNode, inDocumentOrder, localNameOf, qualifiedName, stringValue } from './nodes'

export type Value = readonly XNode[] | string | number | boolean

export interface Context {
  readonly node: XNode
  readonly position: number
  readonly size: number
}

const NUMERAL = /^\s*-?(\d+(\.\d*)?|\.\d+)\s*$/

export function toText(value: Value): string {
  if (typeof value === 'string') return value
  if (typeof value === 'boolean') return String(value)
  if (typeof value === 'number') return Object.is(value, -0) ? '0' : String(value)
  const [first] = inDocumentOrder(value)
  return first ? stringValue(first) : ''
}

export function toNumber(value: Value): number {
  if (typeof value === 'number') return value
  if (typeof value === 'boolean') return value ? 1 : 0
  const text = toText(value)
  return NUMERAL.test(text) ? Number(text) : NaN
}

export function toBoolean(value: Value): boolean {
  if (typeof value === 'boolean') return value
  if (typeof value === 'number') return value !== 0 && !Number.isNaN(value)
  return value.length > 0
}

export function isNodeSet(value: Value): value is readonly XNode[] {
  return typeof value === 'object'
}

function nodeSet(value: Value | undefined, name: string): readonly XNode[] {
  if (value === undefined || isNodeSet(value)) return value ?? []
  throw new TypeError(`XPath ${name}() takes a node-set`)
}

const first = (value: Value | undefined, context: Context): XNode | undefined =>
  value === undefined ? context.node : inDocumentOrder(nodeSet(value, 'name'))[0]

const text = (value: Value | undefined, context: Context): string => toText(value ?? [context.node])

interface XFunction {
  readonly arity: readonly [number, number]
  call(context: Context, args: readonly Value[]): Value
}

const LIBRARY: Readonly<Record<string, XFunction>> = {
  last: { arity: [0, 0], call: (context) => context.size },
  position: { arity: [0, 0], call: (context) => context.position },
  count: { arity: [1, 1], call: (_, [set]) => nodeSet(set, 'count').length },
  name: { arity: [0, 1], call: (context, [set]) => {
    const node = first(set, context)
    return node ? qualifiedName(node) : ''
  } },
  'local-name': { arity: [0, 1], call: (context, [set]) => {
    const node = first(set, context)
    return node ? localNameOf(node) : ''
  } },
  string: { arity: [0, 1], call: (context, [value]) => text(value, context) },
  concat: { arity: [2, Infinity], call: (_, args) => args.map(toText).join('') },
  'starts-with': { arity: [2, 2], call: (_, [a, b]) => toText(a!).startsWith(toText(b!)) },
  contains: { arity: [2, 2], call: (_, [a, b]) => toText(a!).includes(toText(b!)) },
  'string-length': { arity: [0, 1], call: (context, [value]) => [...text(value, context)].length },
  'normalize-space': { arity: [0, 1], call: (context, [value]) => text(value, context).split(/[ \t\r\n]+/).filter(Boolean).join(' ') },
  not: { arity: [1, 1], call: (_, [value]) => !toBoolean(value!) },
  true: { arity: [0, 0], call: () => true },
  false: { arity: [0, 0], call: () => false },
  boolean: { arity: [1, 1], call: (_, [value]) => toBoolean(value!) },
  number: { arity: [0, 1], call: (context, [value]) => toNumber(value ?? [context.node]) },
}

export function arity(name: string): readonly [number, number] | null {
  return Object.hasOwn(LIBRARY, name) ? LIBRARY[name]!.arity : null
}

export function call(name: string, context: Context, args: readonly Value[]): Value {
  return LIBRARY[name]!.call(context, args)
}
