import { DOMException } from '../../core/exception'
import { tag } from '../../core/host'
import { setAttribute, type Element } from '../element'
import { legacy } from '../legacy'
import { dom, ID } from '../realm'

export const DATASET = Symbol('dataset')

const WHITESPACE = /[\t\n\f\r ]+/

const STATE = Symbol('tokens')

interface TokenState {
  readonly element: Element
  readonly attribute: string
  readonly supported: readonly string[] | null
  text: string | null
  tokens: string[]
}

function current({ element, attribute }: TokenState): string {
  const id = element[ID]
  return attribute === 'class' ? dom.className(id) : (dom.getAttribute(id, attribute) ?? '')
}

function read(list: DOMTokenList): string[] {
  const state = list[STATE]
  const text = current(state)
  if (text !== state.text) {
    state.text = text
    const tokens: string[] = []
    for (const token of text.split(WHITESPACE)) if (token && !tokens.includes(token)) tokens.push(token)
    state.tokens = tokens
  }
  return state.tokens
}

function write(list: DOMTokenList, tokens: string[]): void {
  const { element, attribute } = list[STATE]
  if (tokens.length === 0 && !dom.hasAttribute(element[ID], attribute)) return
  setAttribute(element, attribute, tokens.join(' '))
}

export class DOMTokenList {
  readonly [STATE]: TokenState

  constructor(element: Element, attribute: string, supported: readonly string[] | null = null) {
    this[STATE] = { element, attribute, supported, text: null, tokens: [] }
  }

  static #check(token: string, method: string): string {
    const t = String(token)
    if (t === '') throw new DOMException(`Failed to execute '${method}' on 'DOMTokenList': The token provided must not be empty.`, 'SyntaxError')
    if (/[\t\n\f\r ]/.test(t)) {
      throw new DOMException(
        `Failed to execute '${method}' on 'DOMTokenList': The token provided ('${t}') contains HTML space characters, which are not valid in tokens.`,
        'InvalidCharacterError',
      )
    }
    return t
  }

  get length(): number {
    return read(this).length
  }

  get value(): string {
    return current(this[STATE])
  }
  set value(value: string) {
    setAttribute(this[STATE].element, this[STATE].attribute, String(value))
  }

  item(index: number): string | null {
    return read(this)[index] ?? null
  }

  contains(token: string): boolean {
    return read(this).includes(String(token))
  }

  add(...tokens: string[]): void {
    const list = read(this).slice()
    for (const token of tokens) {
      const t = DOMTokenList.#check(token, 'add')
      if (!list.includes(t)) list.push(t)
    }
    write(this, list)
  }

  remove(...tokens: string[]): void {
    const checked = tokens.map((t) => DOMTokenList.#check(t, 'remove'))
    write(this, read(this).filter((t) => !checked.includes(t)))
  }

  toggle(token: string, force?: boolean): boolean {
    const t = DOMTokenList.#check(token, 'toggle')
    const list = read(this)
    const has = list.includes(t)
    if (has) {
      if (force === true) return true
      write(this, list.filter((x) => x !== t))
      return false
    }
    if (force === false) return false
    write(this, [...list, t])
    return true
  }

  replace(token: string, replacement: string): boolean {
    const t = DOMTokenList.#check(token, 'replace'), r = DOMTokenList.#check(replacement, 'replace')
    const list = read(this)
    const at = list.indexOf(t)
    if (at < 0) return false
    const next = list.slice()
    if (next.includes(r)) next.splice(at, 1)
    else next[at] = r
    write(this, next)
    return true
  }

  supports(token: string): boolean {
    const { supported } = this[STATE]
    if (!supported) throw new TypeError(`Failed to execute 'supports' on 'DOMTokenList': DOMTokenList has no supported tokens.`)
    return supported.includes(String(token).toLowerCase())
  }

  forEach(callback: (value: string, index: number, list: DOMTokenList) => void, thisArg?: unknown): void {
    for (const [i, v] of read(this).slice().entries()) callback.call(thisArg, v, i, this)
  }

  keys(): IterableIterator<number> {
    return read(this).slice().keys()
  }

  values(): IterableIterator<string> {
    return read(this).slice().values()
  }

  entries(): IterableIterator<[number, string]> {
    return read(this).slice().entries()
  }

  [Symbol.iterator](): IterableIterator<string> {
    return this.values()
  }

  toString(): string {
    return this.value
  }
}
tag(DOMTokenList)

const INDEXED = legacy<DOMTokenList>({ length: (list) => read(list).length, item: (list, index) => read(list)[index] ?? null })

export function indexedTokens(element: Element, attribute: string, supported: readonly string[] | null = null): DOMTokenList {
  return new Proxy(new DOMTokenList(element, attribute, supported), INDEXED)
}

export function tokenList(element: Element, key: symbol, attribute: string, supported: readonly string[] | null = null): DOMTokenList {
  const holder = element as unknown as Record<symbol, DOMTokenList | undefined>
  holder[key] ??= indexedTokens(element, attribute, supported)
  return holder[key]
}

export class DOMStringMap {}
tag(DOMStringMap)

function dataName(key: string): string | null {
  if (/-[a-z]/.test(key)) return null
  return `data-${key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}`
}

function dataKey(attribute: string): string | null {
  if (!attribute.startsWith('data-')) return null
  return attribute.slice(5).replace(/-([a-z])/g, (_, c: string) => c.toUpperCase())
}

export function dataset(element: Element): DOMStringMap {
  const holder = element as unknown as { [DATASET]: object | null }
  if (holder[DATASET]) return holder[DATASET] as DOMStringMap
  const map = new Proxy(new DOMStringMap(), {
    get(target, key) {
      if (typeof key !== 'string') return Reflect.get(target, key)
      const name = dataName(key)
      return name === null ? undefined : (dom.getAttribute(element[ID], name) ?? undefined)
    },
    set(target, key, value) {
      if (typeof key !== 'string') return Reflect.set(target, key, value)
      const name = dataName(key)
      if (name === null) throw new DOMException(`Failed to set a named property on 'DOMStringMap': '${key}' is not a valid property name.`, 'SyntaxError')
      setAttribute(element, name, String(value))
      return true
    },
    deleteProperty(_target, key) {
      if (typeof key !== 'string') return true
      const name = dataName(key)
      if (name !== null) setAttribute(element, name, null)
      return true
    },
    has(target, key) {
      if (typeof key !== 'string') return Reflect.has(target, key)
      const name = dataName(key)
      return name !== null && dom.hasAttribute(element[ID], name)
    },
    ownKeys() {
      const list = dom.attributes(element[ID])
      const keys: string[] = []
      for (let i = 0; i < list.length; i += 2) {
        const key = dataKey(list[i]!)
        if (key !== null) keys.push(key)
      }
      return keys
    },
    getOwnPropertyDescriptor(_target, key) {
      if (typeof key !== 'string') return undefined
      const name = dataName(key)
      const value = name === null ? null : dom.getAttribute(element[ID], name)
      return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true }
    },
  })
  holder[DATASET] = map
  return map
}
