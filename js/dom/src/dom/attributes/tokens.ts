import { DOMException } from '../../core/exception'
import { tag } from '../../core/host'
import { setAttribute, type Element } from '../element'
import { dom, idOf } from '../realm'

export const DATASET = Symbol('dataset')

const WHITESPACE = /[\t\n\f\r ]+/

export class DOMTokenList {
  readonly #element: Element
  readonly #attribute: string
  #text: string | null = null
  #tokens: string[] = []
  readonly #supported: readonly string[] | null

  constructor(element: Element, attribute: string, supported: readonly string[] | null = null) {
    this.#element = element
    this.#attribute = attribute
    this.#supported = supported
  }

  #current(): string {
    const id = idOf(this.#element)
    return this.#attribute === 'class' ? dom.className(id) : (dom.getAttribute(id, this.#attribute) ?? '')
  }

  #read(): string[] {
    const text = this.#current()
    if (text !== this.#text) {
      this.#text = text
      const tokens: string[] = []
      for (const token of text.split(WHITESPACE)) if (token && !tokens.includes(token)) tokens.push(token)
      this.#tokens = tokens
    }
    return this.#tokens
  }

  #write(tokens: string[]): void {
    if (tokens.length === 0 && !dom.hasAttribute(idOf(this.#element), this.#attribute)) return
    setAttribute(this.#element, this.#attribute, tokens.join(' '))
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
    return this.#read().length
  }

  get value(): string {
    return this.#current()
  }
  set value(value: string) {
    setAttribute(this.#element, this.#attribute, String(value))
  }

  item(index: number): string | null {
    return this.#read()[index] ?? null
  }

  contains(token: string): boolean {
    return this.#read().includes(String(token))
  }

  add(...tokens: string[]): void {
    const list = this.#read().slice()
    for (const token of tokens) {
      const t = DOMTokenList.#check(token, 'add')
      if (!list.includes(t)) list.push(t)
    }
    this.#write(list)
  }

  remove(...tokens: string[]): void {
    const checked = tokens.map((t) => DOMTokenList.#check(t, 'remove'))
    this.#write(this.#read().filter((t) => !checked.includes(t)))
  }

  toggle(token: string, force?: boolean): boolean {
    const t = DOMTokenList.#check(token, 'toggle')
    const list = this.#read()
    const has = list.includes(t)
    if (has) {
      if (force === true) return true
      this.#write(list.filter((x) => x !== t))
      return false
    }
    if (force === false) return false
    this.#write([...list, t])
    return true
  }

  replace(token: string, replacement: string): boolean {
    const t = DOMTokenList.#check(token, 'replace'), r = DOMTokenList.#check(replacement, 'replace')
    const list = this.#read()
    const at = list.indexOf(t)
    if (at < 0) return false
    const next = list.slice()
    if (next.includes(r)) next.splice(at, 1)
    else next[at] = r
    this.#write(next)
    return true
  }

  supports(token: string): boolean {
    if (!this.#supported) throw new TypeError(`Failed to execute 'supports' on 'DOMTokenList': DOMTokenList has no supported tokens.`)
    return this.#supported.includes(String(token).toLowerCase())
  }

  forEach(callback: (value: string, index: number, list: DOMTokenList) => void, thisArg?: unknown): void {
    for (const [i, v] of this.#read().slice().entries()) callback.call(thisArg, v, i, this)
  }

  keys(): IterableIterator<number> {
    return this.#read().slice().keys()
  }

  values(): IterableIterator<string> {
    return this.#read().slice().values()
  }

  entries(): IterableIterator<[number, string]> {
    return this.#read().slice().entries()
  }

  [Symbol.iterator](): IterableIterator<string> {
    return this.values()
  }

  toString(): string {
    return this.value
  }
}
tag(DOMTokenList)

export function tokenList(element: Element, key: symbol, attribute: string, supported: readonly string[] | null = null): DOMTokenList {
  const holder = element as unknown as Record<symbol, DOMTokenList | undefined>
  holder[key] ??= new DOMTokenList(element, attribute, supported)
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
      return name === null ? undefined : (dom.getAttribute(idOf(element), name) ?? undefined)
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
      return name !== null && dom.hasAttribute(idOf(element), name)
    },
    ownKeys() {
      const list = dom.attributes(idOf(element))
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
      const value = name === null ? null : dom.getAttribute(idOf(element), name)
      return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true }
    },
  })
  holder[DATASET] = map
  return map
}
