import { NONE, NodeType } from '../../native'
import { XML_NS } from '../namespaces'
import { cssString } from '../node'
import { documentId, dom } from '../realm'
import {
  asciiLower, type Env, firstInOrder, localNameOf, nameOf, namespaceUriOf, NodeSet, Order, rootOf, stringValue, type XNode,
} from './model'
import { type Fn, nodeSet, parseNumber, splitSpace, toBoolean, toNumber, toString, type Value } from './values'

type Build = (args: Fn[]) => Fn

function nodeArgument(arg: Fn | undefined, name: (node: XNode) => string): Fn {
  if (!arg) return (_env, node) => name(node)
  return (env, node, position, size) => {
    const first = firstInOrder(nodeSet(arg(env, node, position, size)))
    return first === null ? '' : name(first)
  }
}

function stringArgument(arg: Fn | undefined, env: Env, node: XNode, position: number, size: number): string {
  return arg ? toString(arg(env, node, position, size)) : stringValue(node)
}

function elementWithId(root: number, key: string): number {
  if (root === documentId) return dom.getElementById(key)
  if (dom.nodeType(root) === NodeType.Element && dom.getAttribute(root, 'id') === key) return root
  return dom.querySelector(root, `[id=${cssString(key)}]`)
}

function idFunction(env: Env, node: XNode, value: Value): NodeSet {
  const keys: string[] = []
  if (value instanceof NodeSet) for (const item of value.nodes) keys.push(...splitSpace(stringValue(item)))
  else keys.push(...splitSpace(toString(value)))
  const root = rootOf(node)
  if (root === NONE || keys.length === 0) return new NodeSet([], Order.Flat, true)
  const found: XNode[] = []
  const seen = new Set<string>()
  for (const key of keys) {
    if (seen.has(key)) continue
    seen.add(key)
    const id = elementWithId(root, key)
    if (id !== NONE) found.push(id)
  }
  return new NodeSet(env.sort(found, true), Order.Sorted, true)
}

function lang(node: XNode, wanted: string): boolean {
  let id = typeof node === 'number' ? node : node.owner
  for (; id !== NONE; id = dom.parent(id)) {
    if (dom.nodeType(id) !== NodeType.Element) continue
    const value = dom.getAttributeNS(id, XML_NS, 'lang')
    if (value === null) continue
    const have = asciiLower(value)
    const want = asciiLower(wanted)
    return have === want || (have.startsWith(want) && have[want.length] === '-')
  }
  return false
}

function substring(text: string, start: number, length: number | null): string {
  const from = Math.round(start)
  if (Number.isNaN(from)) return ''
  const first = Math.max(from, 1)
  if (length === null) return first === Infinity ? '' : text.slice(first - 1)
  const end = from + Math.round(length)
  if (!(end > first)) return ''
  return text.slice(first - 1, Math.min(end, text.length + 1) - 1)
}

function normalizeSpace(text: string): string {
  return splitSpace(text).join(' ')
}

function translate(text: string, from: string, to: string): string {
  let out = ''
  for (let i = 0; i < text.length; i++) {
    const c = text[i]!
    const at = from.indexOf(c)
    if (at < 0) out += c
    else if (at < to.length) out += to[at]
  }
  return out
}

export const LIBRARY: Readonly<Record<string, Build>> = {
  'last': () => (_env, _node, _position, size) => size,
  'position': () => (_env, _node, position) => position,
  'count': ([arg]) => (env, node, position, size) => nodeSet(arg!(env, node, position, size)).nodes.length,
  'id': ([arg]) => (env, node, position, size) => idFunction(env, node, arg!(env, node, position, size)),
  'local-name': ([arg]) => nodeArgument(arg, localNameOf),
  'namespace-uri': ([arg]) => nodeArgument(arg, namespaceUriOf),
  'name': ([arg]) => nodeArgument(arg, nameOf),
  'string': ([arg]) => (env, node, position, size) => stringArgument(arg, env, node, position, size),
  'concat': (args) => (env, node, position, size) => {
    let out = ''
    for (const arg of args) out += toString(arg(env, node, position, size))
    return out
  },
  'starts-with': ([a, b]) => (env, node, position, size) => toString(a!(env, node, position, size)).startsWith(toString(b!(env, node, position, size))),
  'contains': ([a, b]) => (env, node, position, size) => toString(a!(env, node, position, size)).includes(toString(b!(env, node, position, size))),
  'substring-before': ([a, b]) => (env, node, position, size) => {
    const text = toString(a!(env, node, position, size))
    const at = text.indexOf(toString(b!(env, node, position, size)))
    return at < 0 ? '' : text.slice(0, at)
  },
  'substring-after': ([a, b]) => (env, node, position, size) => {
    const text = toString(a!(env, node, position, size))
    const needle = toString(b!(env, node, position, size))
    const at = text.indexOf(needle)
    return at < 0 ? '' : text.slice(at + needle.length)
  },
  'substring': ([a, b, c]) => (env, node, position, size) =>
    substring(toString(a!(env, node, position, size)), toNumber(b!(env, node, position, size)), c ? toNumber(c(env, node, position, size)) : null),
  'string-length': ([arg]) => (env, node, position, size) => stringArgument(arg, env, node, position, size).length,
  'normalize-space': ([arg]) => (env, node, position, size) => normalizeSpace(stringArgument(arg, env, node, position, size)),
  'translate': ([a, b, c]) => (env, node, position, size) =>
    translate(toString(a!(env, node, position, size)), toString(b!(env, node, position, size)), toString(c!(env, node, position, size))),
  'boolean': ([arg]) => (env, node, position, size) => toBoolean(arg!(env, node, position, size)),
  'not': ([arg]) => (env, node, position, size) => !toBoolean(arg!(env, node, position, size)),
  'true': () => () => true,
  'false': () => () => false,
  'lang': ([arg]) => (env, node, position, size) => lang(node, toString(arg!(env, node, position, size))),
  'number': ([arg]) => (env, node, position, size) => (arg ? toNumber(arg(env, node, position, size)) : parseNumber(stringValue(node))),
  'sum': ([arg]) => (env, node, position, size) => {
    let total = 0
    for (const item of nodeSet(arg!(env, node, position, size)).nodes) total += parseNumber(stringValue(item))
    return total
  },
  'floor': ([arg]) => (env, node, position, size) => Math.floor(toNumber(arg!(env, node, position, size))),
  'ceiling': ([arg]) => (env, node, position, size) => Math.ceil(toNumber(arg!(env, node, position, size))),
  'round': ([arg]) => (env, node, position, size) => Math.round(toNumber(arg!(env, node, position, size))),
}
