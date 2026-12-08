import { changed, documentId, dom, ID } from './realm'
import { adoptable, sheetKey, type CSSStyleSheet } from './style'

interface Root {
  readonly [ID]: number
}

interface Backing {
  length: number
  [index: number]: CSSStyleSheet
}

type Sheets = {
  readonly list: Backing
  readonly root: Root
  readonly document: () => number
  readonly what: string
  proxy: CSSStyleSheet[]
}

const roots = new WeakMap<Root, Sheets>()

const INDEX = /^(?:0|[1-9]\d*)$/

function indexOf(key: string | symbol): number {
  if (typeof key !== 'string' || !INDEX.test(key)) return -1
  const n = Number(key)
  return n < 2 ** 32 - 1 ? n : -1
}

function backing(): Backing {
  const list: unknown[] = []
  Object.setPrototypeOf(list, null)
  return list as unknown as Backing
}

function put(list: Backing, index: number, sheet: CSSStyleSheet): void {
  Object.defineProperty(list, index, { value: sheet, writable: true, enumerable: true, configurable: true })
}

function commit(sheets: Sheets): void {
  const { root, list } = sheets
  if (sheets.document() !== documentId) return
  const keys = new Uint32Array(list.length)
  for (let i = 0; i < list.length; i++) keys[i] = sheetKey(list[i]!)
  dom.adoptSheets(root[ID], keys)
  changed()
}

function setLength(sheets: Sheets, value: unknown): boolean {
  const length = Number(value) >>> 0
  if (length !== Number(value)) throw new RangeError('Invalid array length')
  if (length > sheets.list.length) return false
  if (length === sheets.list.length) return true
  sheets.list.length = length
  commit(sheets)
  return true
}

function setIndex(sheets: Sheets, index: number, value: unknown): boolean {
  if (index > sheets.list.length) return false
  put(sheets.list, index, adoptable(value, sheets.document(), sheets.what))
  commit(sheets)
  return true
}

function handler(sheets: Sheets): ProxyHandler<CSSStyleSheet[]> {
  const { list } = sheets
  return {
    defineProperty(target, key, descriptor) {
      const own = (name: string) => Object.hasOwn(descriptor, name)
      const accessor = own('get') || own('set')
      if (key === 'length') {
        if (accessor || descriptor.configurable === true || descriptor.enumerable === true || descriptor.writable === false) return false
        return own('value') ? setLength(sheets, descriptor.value) : true
      }
      const index = indexOf(key)
      if (index < 0) return Reflect.defineProperty(target, key, descriptor)
      if (accessor || descriptor.configurable === false || descriptor.enumerable === false || descriptor.writable === false) return false
      return own('value') ? setIndex(sheets, index, descriptor.value) : true
    },
    deleteProperty(target, key) {
      if (key === 'length') return false
      const index = indexOf(key)
      if (index < 0) return Reflect.deleteProperty(target, key)
      if (index !== list.length - 1) return false
      list.length = index
      commit(sheets)
      return true
    },
    get(target, key, receiver) {
      if (key === 'length') return list.length
      const index = indexOf(key)
      if (index < 0) return Reflect.get(target, key, receiver)
      return index < list.length ? list[index] : undefined
    },
    getOwnPropertyDescriptor(target, key) {
      if (key === 'length') return { value: list.length, writable: true, enumerable: false, configurable: false }
      const index = indexOf(key)
      if (index < 0) return Reflect.getOwnPropertyDescriptor(target, key)
      if (index >= list.length) return undefined
      return { value: list[index], writable: true, enumerable: true, configurable: true }
    },
    has(target, key) {
      if (key === 'length') return true
      const index = indexOf(key)
      if (index < 0) return Reflect.has(target, key)
      return index < list.length
    },
    ownKeys(target) {
      const keys: (string | symbol)[] = []
      for (let i = 0; i < list.length; i++) keys.push(String(i))
      return keys.concat(Reflect.ownKeys(target))
    },
    preventExtensions() {
      return false
    },
    set(target, key, value, receiver) {
      if (key === 'length') return setLength(sheets, value)
      const index = indexOf(key)
      if (index < 0) return Reflect.set(target, key, value, receiver)
      return setIndex(sheets, index, value)
    },
  }
}

function sheetsOf(root: Root, document: () => number, what: string): Sheets {
  const held = roots.get(root)
  if (held) return held
  const sheets: Sheets = { list: backing(), root, document, what, proxy: [] }
  sheets.proxy = new Proxy<CSSStyleSheet[]>([], handler(sheets))
  roots.set(root, sheets)
  return sheets
}

function sequence(value: unknown, what: string): unknown[] {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) throw new TypeError(`${what}: The provided value cannot be converted to a sequence.`)
  if (typeof (value as { [Symbol.iterator]?: unknown })[Symbol.iterator] !== 'function') throw new TypeError(`${what}: The object must have a callable @@iterator property.`)
  return Array.from(value as Iterable<unknown>)
}

export function adoptedStyleSheets(proto: object, document: (root: Root) => number, interfaceName: string): void {
  const what = `Failed to set the 'adoptedStyleSheets' property on '${interfaceName}'`
  Object.defineProperty(proto, 'adoptedStyleSheets', {
    get(this: Root) {
      return sheetsOf(this, () => document(this), what).proxy
    },
    set(this: Root, value: unknown) {
      const sheets = sheetsOf(this, () => document(this), what)
      const node = sheets.document()
      const taken = sequence(value, what).map((sheet) => adoptable(sheet, node, what))
      sheets.list.length = 0
      taken.forEach((sheet, i) => put(sheets.list, i, sheet))
      commit(sheets)
    },
    enumerable: true,
    configurable: true,
  })
}

export function adoptedSheetsOf(root: Root): CSSStyleSheet[] {
  const list = roots.get(root)?.list
  return list ? Array.from({ length: list.length }, (_, i) => list[i]!) : []
}
