import { type Env, firstInOrder, NodeSet, stringValue, type XNode } from './model'
import { XPathError } from './syntax'

export type Value = number | string | boolean | NodeSet

export type Fn = (env: Env, node: XNode, position: number, size: number) => Value

export function typeError(): XPathError {
  return new XPathError('SyntaxError', 'Type conversion failed while evaluating the expression.')
}

export function nodeSet(value: Value): NodeSet {
  if (value instanceof NodeSet) return value
  throw typeError()
}

const NUMERIC = /^[\x20\x09\x0d\x0a]*(-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+))[\x20\x09\x0d\x0a]*$/

export function parseNumber(text: string): number {
  const match = NUMERIC.exec(text)
  return match ? Number(match[1]) : NaN
}

export function numberToString(value: number): string {
  if (Number.isNaN(value)) return 'NaN'
  if (value === 0) return '0'
  if (value === Infinity) return 'Infinity'
  if (value === -Infinity) return '-Infinity'
  const text = String(value)
  const e = text.indexOf('e')
  if (e < 0) return text
  const negative = text[0] === '-'
  const mantissa = text.slice(negative ? 1 : 0, e)
  const exponent = Number(text.slice(e + 1))
  const point = mantissa.indexOf('.')
  const digits = point < 0 ? mantissa : mantissa.slice(0, point) + mantissa.slice(point + 1)
  const whole = (point < 0 ? mantissa.length : point) + exponent
  let out: string
  if (whole <= 0) out = `0.${'0'.repeat(-whole)}${digits}`
  else if (whole >= digits.length) out = digits + '0'.repeat(whole - digits.length)
  else out = `${digits.slice(0, whole)}.${digits.slice(whole)}`
  return negative ? `-${out}` : out
}

export function toBoolean(value: Value): boolean {
  switch (typeof value) {
    case 'boolean':
      return value
    case 'number':
      return value !== 0 && !Number.isNaN(value)
    case 'string':
      return value.length > 0
    default:
      return value.nodes.length > 0
  }
}

export function toString(value: Value): string {
  switch (typeof value) {
    case 'string':
      return value
    case 'number':
      return numberToString(value)
    case 'boolean':
      return value ? 'true' : 'false'
    default: {
      const first = firstInOrder(value)
      return first === null ? '' : stringValue(first)
    }
  }
}

export function toNumber(value: Value): number {
  switch (typeof value) {
    case 'number':
      return value
    case 'string':
      return parseNumber(value)
    case 'boolean':
      return value ? 1 : 0
    default:
      return parseNumber(toString(value))
  }
}

const XML_SPACE = /[\x20\x09\x0d\x0a]+/

export function splitSpace(text: string): string[] {
  return text.split(XML_SPACE).filter((part) => part.length > 0)
}
