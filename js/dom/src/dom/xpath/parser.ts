import type { DOMException } from '../../core/exception'
import { arity } from './functions'
import { invalid, tokenize, type Token } from './lexer'
import { AXES } from './nodes'

export type NodeTest = { readonly kind: 'name'; readonly name: string } | { readonly kind: 'node' | 'text' | 'comment' }

export interface Step {
  readonly axis: string
  readonly test: NodeTest
  readonly predicates: readonly Expr[]
}

export type Expr =
  | { readonly type: 'number'; readonly value: number }
  | { readonly type: 'string'; readonly value: string }
  | { readonly type: 'binary'; readonly op: string; readonly left: Expr; readonly right: Expr }
  | { readonly type: 'negate'; readonly expr: Expr }
  | { readonly type: 'call'; readonly name: string; readonly args: readonly Expr[] }
  | { readonly type: 'filter'; readonly expr: Expr; readonly predicates: readonly Expr[] }
  | { readonly type: 'path'; readonly start: 'root' | 'context' | Expr; readonly steps: readonly Step[] }

const NODE_TYPES = new Set(['node', 'text', 'comment'])
const LEVELS: readonly (readonly string[])[] = [['or'], ['and'], ['=', '!='], ['<', '<=', '>', '>='], ['+', '-'], ['multiply', 'div', 'mod']]
const ANY_DESCENDANT: Step = { axis: 'descendant-or-self', test: { kind: 'node' }, predicates: [] }

class Parser {
  #at = 0
  readonly #tokens: Token[]

  constructor(readonly source: string) {
    this.#tokens = tokenize(source)
  }

  parse(): Expr {
    const expr = this.#binary(0)
    if (this.#peek()) throw this.#fail('unexpected text after the expression')
    return expr
  }

  #peek(ahead = 0): Token | undefined {
    return this.#tokens[this.#at + ahead]
  }

  #is(text: string, ahead = 0): boolean {
    const token = this.#peek(ahead)
    return token?.kind === 'sym' && token.text === text
  }

  #take(text: string): boolean {
    if (!this.#is(text)) return false
    this.#at++
    return true
  }

  #expect(text: string): void {
    if (!this.#take(text)) throw this.#fail(`'${text}' expected`)
  }

  #fail(why: string): DOMException {
    return invalid(this.source, why)
  }

  #binary(level: number): Expr {
    if (level === LEVELS.length) return this.#unary()
    let left = this.#binary(level + 1)
    for (let op = this.#operator(level); op; op = this.#operator(level)) left = { type: 'binary', op, left, right: this.#binary(level + 1) }
    return left
  }

  #operator(level: number): string | null {
    const op = LEVELS[level]!.find((text) => this.#is(text))
    if (op) this.#at++
    return op ?? null
  }

  #unary(): Expr {
    if (this.#take('-')) return { type: 'negate', expr: this.#unary() }
    let left = this.#path()
    while (this.#take('|')) left = { type: 'binary', op: '|', left, right: this.#path() }
    return left
  }

  #path(): Expr {
    if (this.#take('/')) return { type: 'path', start: 'root', steps: this.#startsStep() ? this.#steps() : [] }
    if (this.#take('//')) return { type: 'path', start: 'root', steps: [ANY_DESCENDANT, ...this.#steps()] }
    if (this.#startsStep()) return { type: 'path', start: 'context', steps: this.#steps() }
    const primary = this.#primary()
    const predicates = this.#predicates()
    const filter: Expr = predicates.length ? { type: 'filter', expr: primary, predicates } : primary
    if (this.#take('/')) return { type: 'path', start: filter, steps: this.#steps() }
    if (this.#take('//')) return { type: 'path', start: filter, steps: [ANY_DESCENDANT, ...this.#steps()] }
    return filter
  }

  #startsStep(): boolean {
    const token = this.#peek()
    if (!token) return false
    if (token.kind === 'sym') return token.text === '.' || token.text === '..' || token.text === '@'
    if (token.kind !== 'name') return false
    return !this.#is('(', 1) || NODE_TYPES.has(token.text)
  }

  #steps(): Step[] {
    const steps = [this.#step()]
    for (;;) {
      if (this.#take('/')) steps.push(this.#step())
      else if (this.#take('//')) steps.push(ANY_DESCENDANT, this.#step())
      else return steps
    }
  }

  #step(): Step {
    if (this.#take('.')) return { axis: 'self', test: { kind: 'node' }, predicates: [] }
    if (this.#take('..')) return { axis: 'parent', test: { kind: 'node' }, predicates: [] }
    let axis = 'child'
    const token = this.#peek()
    if (this.#take('@')) axis = 'attribute'
    else if (token?.kind === 'name' && this.#is('::', 1)) {
      if (!AXES[token.text]) throw this.#fail(`the axis ${token.text} is not supported`)
      axis = token.text
      this.#at += 2
    }
    return { axis, test: this.#test(), predicates: this.#predicates() }
  }

  #test(): NodeTest {
    const token = this.#peek()
    if (token?.kind !== 'name') throw this.#fail('a node test expected')
    this.#at++
    if (!this.#take('(')) return { kind: 'name', name: token.text }
    this.#expect(')')
    if (!NODE_TYPES.has(token.text)) throw this.#fail(`the node test ${token.text}() is not supported`)
    return { kind: token.text as 'node' | 'text' | 'comment' }
  }

  #predicates(): Expr[] {
    const predicates: Expr[] = []
    while (this.#take('[')) {
      predicates.push(this.#binary(0))
      this.#expect(']')
    }
    return predicates
  }

  #primary(): Expr {
    const token = this.#peek()
    this.#at++
    if (token?.kind === 'num') return { type: 'number', value: token.value }
    if (token?.kind === 'str') return { type: 'string', value: token.value }
    if (token?.kind === 'sym' && token.text === '(') {
      const expr = this.#binary(0)
      this.#expect(')')
      return expr
    }
    if (token?.kind === 'name' && this.#take('(')) return this.#call(token.text)
    if (token?.kind === 'sym' && token.text === '$') throw this.#fail('variables are not supported')
    throw this.#fail(token ? 'unexpected token' : 'the expression ends early')
  }

  #call(name: string): Expr {
    const args: Expr[] = []
    if (!this.#take(')')) {
      do args.push(this.#binary(0))
      while (this.#take(','))
      this.#expect(')')
    }
    const range = arity(name)
    if (!range) throw this.#fail(`the function ${name}() is not supported`)
    const [least, most] = range
    if (args.length < least || args.length > most) throw this.#fail(`${name}() takes ${least === most ? least : `${least} to ${most}`} arguments`)
    return { type: 'call', name, args }
  }
}

export function parse(source: string): Expr {
  return new Parser(String(source)).parse()
}
