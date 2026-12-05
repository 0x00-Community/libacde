import { NONE, NodeType } from '../../native'
import { dom } from '../realm'
import { type AxisPlan, axisNodes, planAxis } from './axes'
import { LIBRARY } from './functions'
import { EMPTY, type Env, NodeSet, Order, rootOf, stringValue, type XNode } from './model'
import { type Ast, type BinaryOp, FUNCTIONS, type Step, type ValueType, XPathError } from './syntax'
import { type Fn, nodeSet, parseNumber, toBoolean, toNumber, toString, type Value } from './values'

interface Predicate {
  readonly fn: Fn
  readonly literal: number | null
  readonly last: boolean
}

interface StepPlan extends AxisPlan {
  readonly predicates: readonly Predicate[]
}

function staticType(ast: Ast): ValueType | null {
  switch (ast.kind) {
    case 'number':
    case 'negate':
      return 'number'
    case 'string':
      return 'string'
    case 'variable':
      return null
    case 'call':
      return FUNCTIONS[ast.name]!.returns
    case 'binary':
      switch (ast.op) {
        case 'or':
        case 'and':
        case '=':
        case '!=':
        case '<':
        case '<=':
        case '>':
        case '>=':
          return 'boolean'
        case '|':
          return 'nodeset'
        default:
          return 'number'
      }
    case 'filter':
    case 'path':
      return 'nodeset'
  }
}

function contextual(ast: Ast): boolean {
  switch (ast.kind) {
    case 'call':
      return ast.name === 'position' || ast.name === 'last' || ast.args.some(contextual)
    case 'binary':
      return contextual(ast.left) || contextual(ast.right)
    case 'negate':
      return contextual(ast.operand)
    case 'filter':
      return contextual(ast.primary)
    case 'path':
      return ast.start !== null && contextual(ast.start)
    default:
      return false
  }
}

function positional(ast: Ast): boolean {
  const type = staticType(ast)
  return type === 'number' || type === null || contextual(ast)
}

function collapse(steps: readonly Step[]): Step[] {
  const out: Step[] = []
  for (let i = 0; i < steps.length; i++) {
    const step = steps[i]!
    const next = steps[i + 1]
    if (step.axis === 'descendant-or-self' && step.test.kind === 'node' && step.predicates.length === 0 && next?.axis === 'child' && !next.predicates.some(positional)) {
      out.push({ axis: 'descendant', test: next.test, predicates: next.predicates })
      i++
    } else out.push(step)
  }
  return out
}

function predicate(ast: Ast): Predicate {
  return {
    fn: compileExpr(ast),
    literal: ast.kind === 'number' ? ast.value : null,
    last: ast.kind === 'call' && ast.name === 'last',
  }
}

function applyPredicates(env: Env, nodes: XNode[], predicates: readonly Predicate[], elements: boolean): XNode[] {
  let list = nodes
  const outer = env.elementContext
  for (const p of predicates) {
    const size = list.length
    if (size === 0) return list
    if (p.literal !== null) {
      const at = p.literal
      list = Number.isInteger(at) && at >= 1 && at <= size ? [list[at - 1]!] : []
      continue
    }
    if (p.last) {
      list = [list[size - 1]!]
      continue
    }
    const kept: XNode[] = []
    for (let i = 0; i < size; i++) {
      env.elementContext = elements
      const value = p.fn(env, list[i]!, i + 1, size)
      if (typeof value === 'number' ? value === i + 1 : toBoolean(value)) kept.push(list[i]!)
    }
    env.elementContext = outer
    list = kept
  }
  return list
}

function applyStep(env: Env, set: NodeSet, plan: StepPlan): NodeSet {
  const nodes = set.nodes
  if (nodes.length === 1) {
    let list = axisNodes(env, nodes[0]!, plan, set.elements)
    if (plan.predicates.length) list = applyPredicates(env, list, plan.predicates, plan.elements)
    if (plan.reverse) list.reverse()
    return new NodeSet(list, plan.singleOrder, plan.elements)
  }
  const out: XNode[] = []
  for (let i = 0; i < nodes.length; i++) {
    let list = axisNodes(env, nodes[i]!, plan, set.elements)
    if (plan.predicates.length) list = applyPredicates(env, list, plan.predicates, plan.elements)
    for (let k = 0; k < list.length; k++) out.push(list[k]!)
  }
  const axis = plan.axis
  if (set.order === Order.Flat && (axis === 'child' || axis === 'self' || axis === 'attribute')) return new NodeSet(out, Order.Flat, plan.elements)
  if (set.order === Order.Flat && (axis === 'descendant' || axis === 'descendant-or-self')) return new NodeSet(out, Order.Sorted, plan.elements)
  if (set.order === Order.Sorted && axis === 'attribute') return new NodeSet(out, Order.Flat, plan.elements)
  if (set.order === Order.Sorted && axis === 'self') return new NodeSet(out, Order.Sorted, plan.elements)
  return new NodeSet(env.sort(out, plan.elements), Order.Sorted, plan.elements)
}

export function ordered(env: Env, set: NodeSet): NodeSet {
  return set.order === Order.Unknown ? new NodeSet(env.sort(set.nodes, set.elements), Order.Sorted, set.elements) : set
}

function compilePath(ast: Extract<Ast, { kind: 'path' }>): Fn {
  const plans: StepPlan[] = collapse(ast.steps).map((step) => ({ ...planAxis(step.axis, step.test), predicates: step.predicates.map(predicate) }))
  const start = ast.start ? compileExpr(ast.start) : null
  const absolute = ast.absolute
  return (env, node, position, size) => {
    let set: NodeSet
    if (absolute) {
      const root = rootOf(node)
      if (root === NONE) return EMPTY
      set = new NodeSet([root], Order.Flat, false)
    } else if (start) set = nodeSet(start(env, node, position, size))
    else set = new NodeSet([node], Order.Flat, env.elementContext)
    for (const plan of plans) {
      if (set.nodes.length === 0) return EMPTY
      set = applyStep(env, set, plan)
    }
    return set
  }
}

function compileFilter(ast: Extract<Ast, { kind: 'filter' }>): Fn {
  const primary = compileExpr(ast.primary)
  const predicates = ast.predicates.map(predicate)
  return (env, node, position, size) => {
    const set = ordered(env, nodeSet(primary(env, node, position, size)))
    const list = applyPredicates(env, set.nodes, predicates, set.elements)
    return new NodeSet(list, set.order, set.elements)
  }
}

function union(env: Env, left: Value, right: Value): NodeSet {
  const a = nodeSet(left), b = nodeSet(right)
  if (a.nodes.length === 0) return b
  if (b.nodes.length === 0) return a
  const elements = a.elements && b.elements
  return new NodeSet(env.sort([...a.nodes, ...b.nodes], elements), Order.Sorted, elements)
}

type Relation = '=' | '!=' | '<' | '<=' | '>' | '>='

function relate(op: Relation, a: number | string | boolean, b: number | string | boolean): boolean {
  switch (op) {
    case '=':
      return a === b
    case '!=':
      return a !== b
    case '<':
      return a < b
    case '<=':
      return a <= b
    case '>':
      return a > b
    case '>=':
      return a >= b
  }
}

const FLIPPED: Readonly<Record<Relation, Relation>> = { '=': '=', '!=': '!=', '<': '>', '<=': '>=', '>': '<', '>=': '<=' }

function compareSets(op: Relation, left: NodeSet, right: NodeSet): boolean {
  if (left.nodes.length === 0 || right.nodes.length === 0) return false
  if (op === '=' || op === '!=') {
    const values = new Set(left.nodes.map(stringValue))
    for (const node of right.nodes) {
      const value = stringValue(node)
      if (op === '=' ? values.has(value) : values.size > 1 || !values.has(value)) return true
    }
    return false
  }
  let low = Infinity, high = -Infinity
  for (const node of right.nodes) {
    const n = parseNumber(stringValue(node))
    if (Number.isNaN(n)) continue
    if (n < low) low = n
    if (n > high) high = n
  }
  if (low > high) return false
  for (const node of left.nodes) {
    const n = parseNumber(stringValue(node))
    if (Number.isNaN(n)) continue
    if (op === '<' ? n < high : op === '<=' ? n <= high : op === '>' ? n > low : n >= low) return true
  }
  return false
}

function compareSetTo(op: Relation, set: NodeSet, other: number | string | boolean): boolean {
  if (typeof other === 'boolean') {
    const mine = toBoolean(set)
    return op === '=' || op === '!=' ? relate(op, mine, other) : relate(op, mine ? 1 : 0, other ? 1 : 0)
  }
  for (const node of set.nodes) {
    const value = stringValue(node)
    if (typeof other === 'number' || (op !== '=' && op !== '!=')) {
      if (relate(op, parseNumber(value), typeof other === 'number' ? other : parseNumber(other))) return true
    } else if (relate(op, value, other)) return true
  }
  return false
}

function compare(op: Relation, left: Value, right: Value): boolean {
  if (left instanceof NodeSet) return right instanceof NodeSet ? compareSets(op, left, right) : compareSetTo(op, left, right)
  if (right instanceof NodeSet) return compareSetTo(FLIPPED[op], right, left)
  if (op === '=' || op === '!=') {
    if (typeof left === 'boolean' || typeof right === 'boolean') return relate(op, toBoolean(left), toBoolean(right))
    if (typeof left === 'number' || typeof right === 'number') return relate(op, toNumber(left), toNumber(right))
    return relate(op, toString(left), toString(right))
  }
  return relate(op, toNumber(left), toNumber(right))
}

function compileBinary(op: BinaryOp, left: Fn, right: Fn): Fn {
  switch (op) {
    case 'or':
      return (env, node, position, size) => toBoolean(left(env, node, position, size)) || toBoolean(right(env, node, position, size))
    case 'and':
      return (env, node, position, size) => toBoolean(left(env, node, position, size)) && toBoolean(right(env, node, position, size))
    case '|':
      return (env, node, position, size) => union(env, left(env, node, position, size), right(env, node, position, size))
    case '+':
      return (env, node, position, size) => toNumber(left(env, node, position, size)) + toNumber(right(env, node, position, size))
    case '-':
      return (env, node, position, size) => toNumber(left(env, node, position, size)) - toNumber(right(env, node, position, size))
    case '*':
      return (env, node, position, size) => toNumber(left(env, node, position, size)) * toNumber(right(env, node, position, size))
    case 'div':
      return (env, node, position, size) => toNumber(left(env, node, position, size)) / toNumber(right(env, node, position, size))
    case 'mod':
      return (env, node, position, size) => toNumber(left(env, node, position, size)) % toNumber(right(env, node, position, size))
    default:
      return (env, node, position, size) => compare(op, left(env, node, position, size), right(env, node, position, size))
  }
}

function compileExpr(ast: Ast): Fn {
  switch (ast.kind) {
    case 'number': {
      const value = ast.value
      return () => value
    }
    case 'string': {
      const value = ast.value
      return () => value
    }
    case 'variable': {
      const message = `The variable '$${ast.name}' is not defined: DOM XPath has no variable bindings.`
      return () => {
        throw new XPathError('SyntaxError', message)
      }
    }
    case 'negate': {
      const operand = compileExpr(ast.operand)
      return (env, node, position, size) => -toNumber(operand(env, node, position, size))
    }
    case 'binary':
      return compileBinary(ast.op, compileExpr(ast.left), compileExpr(ast.right))
    case 'call':
      return LIBRARY[ast.name]!(ast.args.map(compileExpr))
    case 'filter':
      return compileFilter(ast)
    case 'path':
      return compilePath(ast)
  }
}

export interface Program {
  readonly run: (env: Env, node: XNode) => Value
}

export function compile(ast: Ast): Program {
  const fn = compileExpr(ast)
  return {
    run: (env, node) => {
      env.elementContext = typeof node === 'number' && dom.nodeType(node) === NodeType.Element
      return fn(env, node, 1, 1)
    },
  }
}

