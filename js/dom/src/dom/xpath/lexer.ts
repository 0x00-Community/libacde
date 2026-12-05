import { DOMException } from '../../core/exception'

export type Token =
  | { readonly kind: 'name'; readonly text: string }
  | { readonly kind: 'num'; readonly value: number }
  | { readonly kind: 'str'; readonly value: string }
  | { readonly kind: 'sym'; readonly text: string }

export function invalid(source: string, why: string): DOMException {
  return new DOMException(`The string '${source}' is not a valid XPath expression: ${why}.`, 'SyntaxError')
}

const SYMBOLS = ['::', '//', '..', '!=', '<=', '>=', '(', ')', '[', ']', '.', '@', ',', '/', '|', '+', '-', '=', '<', '>', '*', '$']
const OPERATOR_WORDS = new Set(['and', 'or', 'mod', 'div'])
const OPERATORS = ['and', 'or', 'mod', 'div', 'multiply', '/', '//', '|', '+', '-', '=', '!=', '<', '<=', '>', '>=']
const AFTER_WHICH_NOT_OPERATOR = new Set(['@', '::', '(', '[', ',', ...OPERATORS])
const NAME = /^[A-Za-z_\u00C0-\uFFFF][\w.\-\u00B7-\uFFFF]*(:([A-Za-z_\u00C0-\uFFFF][\w.\-\u00B7-\uFFFF]*|\*))?/
const NUMBER = /^(\d+(\.\d*)?|\.\d+)/

function operatorContext(previous: Token | undefined): boolean {
  return previous !== undefined && !(previous.kind === 'sym' && AFTER_WHICH_NOT_OPERATOR.has(previous.text))
}

function next(rest: string, previous: Token | undefined, source: string): [Token, number] {
  const number = NUMBER.exec(rest)
  if (number) return [{ kind: 'num', value: Number(number[0]) }, number[0].length]
  if (rest[0] === '"' || rest[0] === "'") {
    const end = rest.indexOf(rest[0], 1)
    if (end < 0) throw invalid(source, 'a string literal is not closed')
    return [{ kind: 'str', value: rest.slice(1, end) }, end + 1]
  }
  const name = NAME.exec(rest)?.[0]
  if (name) return [operatorContext(previous) && OPERATOR_WORDS.has(name) ? { kind: 'sym', text: name } : { kind: 'name', text: name }, name.length]
  const symbol = SYMBOLS.find((s) => rest.startsWith(s))
  if (!symbol) throw invalid(source, `unexpected '${rest[0]}'`)
  if (symbol !== '*') return [{ kind: 'sym', text: symbol }, symbol.length]
  return [operatorContext(previous) ? { kind: 'sym', text: 'multiply' } : { kind: 'name', text: '*' }, 1]
}

export function tokenize(source: string): Token[] {
  const tokens: Token[] = []
  let rest = source.trimStart()
  while (rest) {
    const [token, length] = next(rest, tokens.at(-1), source)
    tokens.push(token)
    rest = rest.slice(length).trimStart()
  }
  return tokens
}
