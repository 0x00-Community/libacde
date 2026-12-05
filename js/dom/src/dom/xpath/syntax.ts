export type Axis =
  | 'ancestor'
  | 'ancestor-or-self'
  | 'attribute'
  | 'child'
  | 'descendant'
  | 'descendant-or-self'
  | 'following'
  | 'following-sibling'
  | 'namespace'
  | 'parent'
  | 'preceding'
  | 'preceding-sibling'
  | 'self'

const AXES: ReadonlySet<string> = new Set<Axis>([
  'ancestor', 'ancestor-or-self', 'attribute', 'child', 'descendant', 'descendant-or-self', 'following', 'following-sibling', 'namespace', 'parent',
  'preceding', 'preceding-sibling', 'self',
])

export const REVERSE_AXES: ReadonlySet<Axis> = new Set<Axis>(['ancestor', 'ancestor-or-self', 'preceding', 'preceding-sibling'])

export type NodeTest =
  | { readonly kind: 'node' }
  | { readonly kind: 'text' }
  | { readonly kind: 'comment' }
  | { readonly kind: 'pi'; readonly target: string | null }
  | { readonly kind: 'name'; readonly namespace: string | null; readonly local: string }

export interface Step {
  readonly axis: Axis
  readonly test: NodeTest
  readonly predicates: readonly Ast[]
}

export type BinaryOp = 'or' | 'and' | '=' | '!=' | '<' | '<=' | '>' | '>=' | '+' | '-' | '*' | 'div' | 'mod' | '|'

export type Ast =
  | { readonly kind: 'number'; readonly value: number }
  | { readonly kind: 'string'; readonly value: string }
  | { readonly kind: 'variable'; readonly name: string }
  | { readonly kind: 'call'; readonly name: string; readonly args: readonly Ast[] }
  | { readonly kind: 'binary'; readonly op: BinaryOp; readonly left: Ast; readonly right: Ast }
  | { readonly kind: 'negate'; readonly operand: Ast }
  | { readonly kind: 'filter'; readonly primary: Ast; readonly predicates: readonly Ast[] }
  | { readonly kind: 'path'; readonly absolute: boolean; readonly start: Ast | null; readonly steps: readonly Step[] }

export type ValueType = 'number' | 'string' | 'boolean' | 'nodeset'

export interface FunctionShape {
  readonly min: number
  readonly max: number
  readonly returns: ValueType
}

export const FUNCTIONS: Readonly<Record<string, FunctionShape>> = {
  'last': { min: 0, max: 0, returns: 'number' },
  'position': { min: 0, max: 0, returns: 'number' },
  'count': { min: 1, max: 1, returns: 'number' },
  'id': { min: 1, max: 1, returns: 'nodeset' },
  'local-name': { min: 0, max: 1, returns: 'string' },
  'namespace-uri': { min: 0, max: 1, returns: 'string' },
  'name': { min: 0, max: 1, returns: 'string' },
  'string': { min: 0, max: 1, returns: 'string' },
  'concat': { min: 2, max: Infinity, returns: 'string' },
  'starts-with': { min: 2, max: 2, returns: 'boolean' },
  'contains': { min: 2, max: 2, returns: 'boolean' },
  'substring-before': { min: 2, max: 2, returns: 'string' },
  'substring-after': { min: 2, max: 2, returns: 'string' },
  'substring': { min: 2, max: 3, returns: 'string' },
  'string-length': { min: 0, max: 1, returns: 'number' },
  'normalize-space': { min: 0, max: 1, returns: 'string' },
  'translate': { min: 3, max: 3, returns: 'string' },
  'boolean': { min: 1, max: 1, returns: 'boolean' },
  'not': { min: 1, max: 1, returns: 'boolean' },
  'true': { min: 0, max: 0, returns: 'boolean' },
  'false': { min: 0, max: 0, returns: 'boolean' },
  'lang': { min: 1, max: 1, returns: 'boolean' },
  'number': { min: 0, max: 1, returns: 'number' },
  'sum': { min: 1, max: 1, returns: 'number' },
  'floor': { min: 1, max: 1, returns: 'number' },
  'ceiling': { min: 1, max: 1, returns: 'number' },
  'round': { min: 1, max: 1, returns: 'number' },
}

export class XPathError extends Error {
  constructor(readonly kind: 'SyntaxError' | 'NamespaceError', message: string) {
    super(message)
  }
}

export type Resolve = (prefix: string) => string | null

const enum T {
  End,
  Literal,
  Number,
  Variable,
  Name,
  Star,
  Axis,
  NodeType,
  Function,
  Operator,
  Slash,
  DoubleSlash,
  Pipe,
  LeftParen,
  RightParen,
  LeftBracket,
  RightBracket,
  Dot,
  DotDot,
  At,
  Comma,
  ColonColon,
}

interface Token {
  readonly type: T
  readonly text: string
  readonly prefix: string | null
  readonly value: number
}

const NAME_START = 'A-Z_a-z\\u00C0-\\u00D6\\u00D8-\\u00F6\\u00F8-\\u02FF\\u0370-\\u037D\\u037F-\\u1FFF\\u200C-\\u200D\\u2070-\\u218F\\u2C00-\\u2FEF\\u3001-\\uD7FF\\uF900-\\uFDCF\\uFDF0-\\uFFFD\\u{10000}-\\u{EFFFF}'
const NAME_CHAR = `${NAME_START}\\-.0-9\\u00B7\\u0300-\\u036F\\u203F-\\u2040`
const NCNAME = new RegExp(`[${NAME_START}][${NAME_CHAR}]*`, 'uy')
const NUMBER = /[0-9]+(?:\.[0-9]*)?|\.[0-9]+/y
const NODE_TYPES: ReadonlySet<string> = new Set(['comment', 'text', 'processing-instruction', 'node'])
const OPERATOR_NAMES: ReadonlySet<string> = new Set(['and', 'or', 'mod', 'div'])

function isSpace(code: number): boolean {
  return code === 0x20 || code === 0x09 || code === 0x0d || code === 0x0a
}

function token(type: T, text: string, prefix: string | null = null, value = 0): Token {
  return { type, text, prefix, value }
}

function operatorBefore(previous: Token | undefined): boolean {
  if (!previous) return false
  switch (previous.type) {
    case T.At:
    case T.ColonColon:
    case T.LeftParen:
    case T.LeftBracket:
    case T.Comma:
    case T.Operator:
    case T.Slash:
    case T.DoubleSlash:
    case T.Pipe:
      return false
    default:
      return true
  }
}

function tokenize(source: string, invalid: () => XPathError): Token[] {
  const out: Token[] = []
  const length = source.length
  let i = 0
  const skipSpace = (at: number): number => {
    while (at < length && isSpace(source.charCodeAt(at))) at++
    return at
  }
  const ncname = (at: number): string | null => {
    NCNAME.lastIndex = at
    const match = NCNAME.exec(source)
    return match ? match[0] : null
  }
  for (;;) {
    i = skipSpace(i)
    if (i >= length) break
    const c = source[i]!
    const previous = out[out.length - 1]
    switch (c) {
      case '(':
        out.push(token(T.LeftParen, c))
        i++
        continue
      case ')':
        out.push(token(T.RightParen, c))
        i++
        continue
      case '[':
        out.push(token(T.LeftBracket, c))
        i++
        continue
      case ']':
        out.push(token(T.RightBracket, c))
        i++
        continue
      case '@':
        out.push(token(T.At, c))
        i++
        continue
      case ',':
        out.push(token(T.Comma, c))
        i++
        continue
      case '|':
        out.push(token(T.Pipe, c))
        i++
        continue
      case '+':
      case '-':
      case '=':
        out.push(token(T.Operator, c))
        i++
        continue
      case '!':
        if (source[i + 1] !== '=') throw invalid()
        out.push(token(T.Operator, '!='))
        i += 2
        continue
      case '<':
      case '>':
        if (source[i + 1] === '=') {
          out.push(token(T.Operator, `${c}=`))
          i += 2
        } else {
          out.push(token(T.Operator, c))
          i++
        }
        continue
      case '/':
        if (source[i + 1] === '/') {
          out.push(token(T.DoubleSlash, '//'))
          i += 2
        } else {
          out.push(token(T.Slash, '/'))
          i++
        }
        continue
      case ':':
        if (source[i + 1] !== ':') throw invalid()
        out.push(token(T.ColonColon, '::'))
        i += 2
        continue
      case '"':
      case "'": {
        const end = source.indexOf(c, i + 1)
        if (end < 0) throw invalid()
        out.push(token(T.Literal, source.slice(i + 1, end)))
        i = end + 1
        continue
      }
      case '*':
        out.push(operatorBefore(previous) ? token(T.Operator, '*') : token(T.Star, '*'))
        i++
        continue
      case '$': {
        const name = ncname(i + 1)
        if (name === null) throw invalid()
        let end = i + 1 + name.length
        let qualified = name
        if (source[end] === ':' && source[end + 1] !== ':') {
          const local = ncname(end + 1)
          if (local === null) throw invalid()
          qualified = `${name}:${local}`
          end += 1 + local.length
        }
        out.push(token(T.Variable, qualified))
        i = end
        continue
      }
    }
    if (c === '.' || (c >= '0' && c <= '9')) {
      if (c === '.' && source[i + 1] === '.') {
        out.push(token(T.DotDot, '..'))
        i += 2
        continue
      }
      NUMBER.lastIndex = i
      const match = NUMBER.exec(source)
      if (match) {
        out.push(token(T.Number, match[0], null, Number(match[0])))
        i += match[0].length
        continue
      }
      out.push(token(T.Dot, '.'))
      i++
      continue
    }
    const name = ncname(i)
    if (name === null) throw invalid()
    let end = i + name.length
    if (operatorBefore(previous)) {
      if (!OPERATOR_NAMES.has(name)) throw invalid()
      out.push(token(T.Operator, name))
      i = end
      continue
    }
    if (source[end] === ':' && source[end + 1] !== ':') {
      if (source[end + 1] === '*') {
        out.push(token(T.Star, '*', name))
        i = end + 2
        continue
      }
      const local = ncname(end + 1)
      if (local === null) throw invalid()
      end += 1 + local.length
      const after = skipSpace(end)
      out.push(token(source[after] === '(' ? T.Function : T.Name, local, name))
      i = end
      continue
    }
    const after = skipSpace(end)
    if (source[after] === '(') out.push(token(NODE_TYPES.has(name) ? T.NodeType : T.Function, name))
    else if (source[after] === ':' && source[after + 1] === ':') {
      if (!AXES.has(name)) throw invalid()
      out.push(token(T.Axis, name))
    } else out.push(token(T.Name, name))
    i = end
  }
  out.push(token(T.End, ''))
  return out
}

const NODE: NodeTest = { kind: 'node' }

class Parser {
  readonly #tokens: Token[]
  readonly #resolve: Resolve | null
  readonly #invalid: () => XPathError
  readonly #unresolvable: () => XPathError
  #at = 0

  constructor(tokens: Token[], resolve: Resolve | null, invalid: () => XPathError, unresolvable: () => XPathError) {
    this.#tokens = tokens
    this.#resolve = resolve
    this.#invalid = invalid
    this.#unresolvable = unresolvable
  }

  #peek(offset = 0): Token {
    return this.#tokens[Math.min(this.#at + offset, this.#tokens.length - 1)]!
  }

  #next(): Token {
    const current = this.#peek()
    if (current.type !== T.End) this.#at++
    return current
  }

  #expect(type: T): Token {
    const current = this.#next()
    if (current.type !== type) throw this.#invalid()
    return current
  }

  #operator(...ops: string[]): string | null {
    const current = this.#peek()
    if (current.type === T.Operator && ops.includes(current.text)) {
      this.#at++
      return current.text
    }
    return null
  }

  parse(): Ast {
    const expr = this.#or()
    if (this.#peek().type !== T.End) throw this.#invalid()
    return expr
  }

  #or(): Ast {
    let left = this.#and()
    while (this.#operator('or')) left = { kind: 'binary', op: 'or', left, right: this.#and() }
    return left
  }

  #and(): Ast {
    let left = this.#equality()
    while (this.#operator('and')) left = { kind: 'binary', op: 'and', left, right: this.#equality() }
    return left
  }

  #equality(): Ast {
    let left = this.#relational()
    for (let op = this.#operator('=', '!='); op; op = this.#operator('=', '!=')) left = { kind: 'binary', op: op as BinaryOp, left, right: this.#relational() }
    return left
  }

  #relational(): Ast {
    let left = this.#additive()
    for (let op = this.#operator('<', '<=', '>', '>='); op; op = this.#operator('<', '<=', '>', '>=')) {
      left = { kind: 'binary', op: op as BinaryOp, left, right: this.#additive() }
    }
    return left
  }

  #additive(): Ast {
    let left = this.#multiplicative()
    for (let op = this.#operator('+', '-'); op; op = this.#operator('+', '-')) left = { kind: 'binary', op: op as BinaryOp, left, right: this.#multiplicative() }
    return left
  }

  #multiplicative(): Ast {
    let left = this.#unary()
    for (let op = this.#operator('*', 'div', 'mod'); op; op = this.#operator('*', 'div', 'mod')) {
      left = { kind: 'binary', op: op as BinaryOp, left, right: this.#unary() }
    }
    return left
  }

  #unary(): Ast {
    if (this.#operator('-')) return { kind: 'negate', operand: this.#unary() }
    return this.#union()
  }

  #union(): Ast {
    let left = this.#path()
    while (this.#peek().type === T.Pipe) {
      this.#at++
      left = { kind: 'binary', op: '|', left, right: this.#path() }
    }
    return left
  }

  #startsStep(type: T): boolean {
    return type === T.Dot || type === T.DotDot || type === T.At || type === T.Axis || type === T.Name || type === T.Star || type === T.NodeType
  }

  #path(): Ast {
    const type = this.#peek().type
    if (type === T.Slash) {
      this.#at++
      const steps: Step[] = []
      if (this.#startsStep(this.#peek().type)) this.#relative(steps)
      return { kind: 'path', absolute: true, start: null, steps }
    }
    if (type === T.DoubleSlash) {
      this.#at++
      const steps: Step[] = [{ axis: 'descendant-or-self', test: NODE, predicates: [] }]
      this.#relative(steps)
      return { kind: 'path', absolute: true, start: null, steps }
    }
    if (this.#startsStep(type)) {
      const steps: Step[] = []
      this.#relative(steps)
      return { kind: 'path', absolute: false, start: null, steps }
    }
    const primary = this.#primary()
    const predicates = this.#predicates()
    const filter: Ast = predicates.length ? { kind: 'filter', primary, predicates } : primary
    const next = this.#peek().type
    if (next !== T.Slash && next !== T.DoubleSlash) return filter
    const steps: Step[] = []
    this.#continue(steps)
    return { kind: 'path', absolute: false, start: filter, steps }
  }

  #continue(steps: Step[]): void {
    const type = this.#next().type
    if (type === T.DoubleSlash) steps.push({ axis: 'descendant-or-self', test: NODE, predicates: [] })
    this.#relative(steps)
  }

  #relative(steps: Step[]): void {
    steps.push(this.#step())
    for (let type = this.#peek().type; type === T.Slash || type === T.DoubleSlash; type = this.#peek().type) {
      this.#at++
      if (type === T.DoubleSlash) steps.push({ axis: 'descendant-or-self', test: NODE, predicates: [] })
      steps.push(this.#step())
    }
  }

  #step(): Step {
    const current = this.#next()
    if (current.type === T.Dot) return { axis: 'self', test: NODE, predicates: [] }
    if (current.type === T.DotDot) return { axis: 'parent', test: NODE, predicates: [] }
    let axis: Axis = 'child'
    let head = current
    if (current.type === T.At) {
      axis = 'attribute'
      head = this.#next()
    } else if (current.type === T.Axis) {
      axis = current.text as Axis
      this.#expect(T.ColonColon)
      head = this.#next()
    }
    const test = this.#nodeTest(head)
    return { axis, test, predicates: this.#predicates() }
  }

  #nodeTest(head: Token): NodeTest {
    if (head.type === T.Star) return { kind: 'name', namespace: head.prefix === null ? null : this.#namespace(head.prefix), local: '*' }
    if (head.type === T.Name) return { kind: 'name', namespace: head.prefix === null ? null : this.#namespace(head.prefix), local: head.text }
    if (head.type !== T.NodeType) throw this.#invalid()
    this.#expect(T.LeftParen)
    let test: NodeTest
    if (head.text === 'processing-instruction') {
      const literal = this.#peek()
      if (literal.type === T.Literal) this.#at++
      test = { kind: 'pi', target: literal.type === T.Literal ? literal.text : null }
    } else test = head.text === 'node' ? NODE : { kind: head.text as 'text' | 'comment' }
    this.#expect(T.RightParen)
    return test
  }

  #namespace(prefix: string): string {
    const namespace = this.#resolve ? this.#resolve(prefix) : null
    if (namespace === null) throw this.#unresolvable()
    return namespace
  }

  #predicates(): Ast[] {
    const out: Ast[] = []
    while (this.#peek().type === T.LeftBracket) {
      this.#at++
      out.push(this.#or())
      this.#expect(T.RightBracket)
    }
    return out
  }

  #primary(): Ast {
    const current = this.#next()
    switch (current.type) {
      case T.Literal:
        return { kind: 'string', value: current.text }
      case T.Number:
        return { kind: 'number', value: current.value }
      case T.Variable: {
        const colon = current.text.indexOf(':')
        if (colon >= 0 && (this.#resolve ? this.#resolve(current.text.slice(0, colon)) : null) === null) throw this.#invalid()
        return { kind: 'variable', name: current.text }
      }
      case T.LeftParen: {
        const expr = this.#or()
        this.#expect(T.RightParen)
        return expr
      }
      case T.Function: {
        const shape = current.prefix === null ? FUNCTIONS[current.text] : undefined
        if (!shape) throw this.#invalid()
        this.#expect(T.LeftParen)
        const args: Ast[] = []
        if (this.#peek().type !== T.RightParen) {
          args.push(this.#or())
          while (this.#peek().type === T.Comma) {
            this.#at++
            args.push(this.#or())
          }
        }
        this.#expect(T.RightParen)
        if (args.length < shape.min || args.length > shape.max) throw this.#invalid()
        return { kind: 'call', name: current.text, args }
      }
      default:
        throw this.#invalid()
    }
  }
}

export function parse(source: string, resolve: Resolve | null): Ast {
  const invalid = () => new XPathError('SyntaxError', `The string '${source}' is not a valid XPath expression.`)
  const unresolvable = () => new XPathError('NamespaceError', `The string '${source}' contains unresolvable namespaces.`)
  return new Parser(tokenize(source, invalid), resolve, invalid, unresolvable).parse()
}
