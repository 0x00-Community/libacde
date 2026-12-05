import { call, type Context, isNodeSet, toBoolean, toNumber, type Value } from './functions'
import { ATTRIBUTE, AXES, COMMENT, ELEMENT, REVERSE_AXES, type XNode, inDocumentOrder, isText, matchesName, rootOf, stringValue } from './nodes'
import type { Expr, NodeTest, Step } from './parser'

const RELATIONS: Readonly<Record<string, (a: number, b: number) => boolean>> = {
  '<': (a, b) => a < b,
  '<=': (a, b) => a <= b,
  '>': (a, b) => a > b,
  '>=': (a, b) => a >= b,
}

const ARITHMETIC: Readonly<Record<string, (a: number, b: number) => number>> = {
  '+': (a, b) => a + b,
  '-': (a, b) => a - b,
  multiply: (a, b) => a * b,
  div: (a, b) => a / b,
  mod: (a, b) => a % b,
}

function same(op: string, a: string | number | boolean, b: string | number | boolean): boolean {
  return (a === b) === (op === '=')
}

function atom(op: string, a: string | number | boolean, b: string | number | boolean): boolean {
  if (RELATIONS[op]) return RELATIONS[op](toNumber(a), toNumber(b))
  if (typeof a === 'boolean' || typeof b === 'boolean') return same(op, toBoolean(a), toBoolean(b))
  if (typeof a === 'number' || typeof b === 'number') return same(op, toNumber(a), toNumber(b))
  return same(op, a, b)
}

function compare(op: string, a: Value, b: Value): boolean {
  if (isNodeSet(a)) {
    if (isNodeSet(b)) return a.some((x) => b.some((y) => atom(op, stringValue(x), stringValue(y))))
    return typeof b === 'boolean' ? atom(op, toBoolean(a), b) : a.some((x) => atom(op, stringValue(x), b))
  }
  if (isNodeSet(b)) return typeof a === 'boolean' ? atom(op, a, toBoolean(b)) : b.some((y) => atom(op, a, stringValue(y)))
  return atom(op, a, b)
}

function passes(node: XNode, axis: string, test: NodeTest): boolean {
  if (test.kind !== 'name') return test.kind === 'node' || (test.kind === 'text' ? isText(node) : node.nodeType === COMMENT)
  return node.nodeType === (axis === 'attribute' ? ATTRIBUTE : ELEMENT) && matchesName(node, test.name)
}

function filter(nodes: readonly XNode[], predicates: readonly Expr[]): readonly XNode[] {
  return predicates.reduce<readonly XNode[]>((kept, predicate) => kept.filter((node, i) => {
    const value = evaluate(predicate, { node, position: i + 1, size: kept.length })
    return typeof value === 'number' ? value === i + 1 : toBoolean(value)
  }), nodes)
}

function step(from: readonly XNode[], { axis, test, predicates }: Step): readonly XNode[] {
  const reached = from.map((node) => filter(AXES[axis]!(node).filter((n) => passes(n, axis, test)), predicates))
  return reached.length === 1 && !REVERSE_AXES.has(axis) ? reached[0]! : inDocumentOrder(reached.flat())
}

function nodeSet(value: Value): readonly XNode[] {
  if (isNodeSet(value)) return value
  throw new TypeError('XPath: a path or a predicate needs a node-set')
}

function path(start: 'root' | 'context' | Expr, steps: readonly Step[], context: Context): readonly XNode[] {
  const from = start === 'root' ? [rootOf(context.node)] : start === 'context' ? [context.node] : inDocumentOrder(nodeSet(evaluate(start, context)))
  return steps.reduce(step, from)
}

export function evaluate(expr: Expr, context: Context): Value {
  switch (expr.type) {
    case 'number':
    case 'string':
      return expr.value
    case 'negate':
      return -toNumber(evaluate(expr.expr, context))
    case 'call':
      return call(expr.name, context, expr.args.map((arg) => evaluate(arg, context)))
    case 'filter':
      return filter(inDocumentOrder(nodeSet(evaluate(expr.expr, context))), expr.predicates)
    case 'path':
      return path(expr.start, expr.steps, context)
    case 'binary':
      return binary(expr.op, expr.left, expr.right, context)
  }
}

function binary(op: string, left: Expr, right: Expr, context: Context): Value {
  if (op === 'or') return toBoolean(evaluate(left, context)) || toBoolean(evaluate(right, context))
  if (op === 'and') return toBoolean(evaluate(left, context)) && toBoolean(evaluate(right, context))
  const [a, b] = [evaluate(left, context), evaluate(right, context)]
  if (op === '|') return inDocumentOrder([...nodeSet(a), ...nodeSet(b)])
  if (ARITHMETIC[op]) return ARITHMETIC[op](toNumber(a), toNumber(b))
  return compare(op, a, b)
}
