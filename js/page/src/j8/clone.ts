const VERSION = 1

const enum Tag {
  Undefined = 1,
  Null,
  True,
  False,
  Number,
  BigInt,
  String,
  BooleanObject,
  NumberObject,
  BigIntObject,
  StringObject,
  Date,
  RegExp,
  ArrayBuffer,
  ResizableArrayBuffer,
  View,
  Map,
  Set,
  Error,
  Array,
  Object,
  Host,
  Reference,
}

const { apply, construct, defineProperty, getOwnPropertyDescriptor, getPrototypeOf, ownKeys } = Reflect
const { hasOwn } = Object
const { isArray } = Array
const { isView } = ArrayBuffer
const { fromCharCode } = String
const { max, min } = Math
const StringOf = String
const stringSlice = String.prototype.slice
const charCodeAt = String.prototype.charCodeAt
const bigintToString = BigInt.prototype.toString
const callOn = <R>(target: unknown, method: (...args: never[]) => R, ...args: unknown[]): R => apply(method as (...a: unknown[]) => R, target, args)

function getter(proto: object, name: PropertyKey): ((this: unknown) => unknown) | null {
  const found = getOwnPropertyDescriptor(proto, name)
  return found && hasOwn(found, 'get') ? ((found.get as (this: unknown) => unknown) ?? null) : null
}

function method<K extends PropertyKey>(proto: object, name: K): (...args: never[]) => unknown {
  const found = getOwnPropertyDescriptor(proto, name)!
  return (hasOwn(found, 'value') ? found.value : undefined) as unknown as (...args: never[]) => unknown
}

const VIEWS = [
  'Int8Array',
  'Uint8Array',
  'Uint8ClampedArray',
  'Int16Array',
  'Uint16Array',
  'Int32Array',
  'Uint32Array',
  'Float16Array',
  'Float32Array',
  'Float64Array',
  'BigInt64Array',
  'BigUint64Array',
  'DataView',
] as const

type ViewMaker = new (buffer: ArrayBuffer, offset: number, length?: number) => object

const VIEW_INDEX = { __proto__: null } as unknown as Record<string, number>
const VIEW_MAKERS: (ViewMaker | undefined)[] = []
for (let i = 0; i < VIEWS.length; i++) {
  VIEW_INDEX[VIEWS[i]!] = i
  VIEW_MAKERS[i] = (globalThis as unknown as Record<string, ViewMaker | undefined>)[VIEWS[i]!]
}

const ERRORS = ['Error', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError'] as const

const ERROR_MAKERS = { __proto__: null } as unknown as Record<string, ErrorConstructor>
for (let i = 0; i < ERRORS.length; i++) ERROR_MAKERS[ERRORS[i]!] = (globalThis as unknown as Record<string, ErrorConstructor>)[ERRORS[i]!]!

const Bytes = Uint8Array
const View = DataView
const Buffer = ArrayBuffer as unknown as new (length: number, options?: { maxByteLength: number }) => ArrayBuffer
const MapMaker = Map
const SetMaker = Set
const DateMaker = Date
const RegExpMaker = RegExp
const ObjectOf = Object
const BigIntOf = BigInt
const ErrorProto = Error.prototype
const PromiseProto = Promise.prototype

const typedArrayProto = getPrototypeOf(Int8Array.prototype) as object
const viewKind = getter(typedArrayProto, Symbol.toStringTag)
const typedLength = getter(typedArrayProto, 'length')!
const typedBuffer = getter(typedArrayProto, 'buffer')!
const typedOffset = getter(typedArrayProto, 'byteOffset')!
const typedSet = method(typedArrayProto, 'set')
const typedSlice = method(typedArrayProto, 'slice')
const viewBuffer = getter(DataView.prototype, 'buffer')!
const viewOffset = getter(DataView.prototype, 'byteOffset')!
const viewLength = getter(DataView.prototype, 'byteLength')!
const setUint16 = method(DataView.prototype, 'setUint16')
const setUint32 = method(DataView.prototype, 'setUint32')
const setFloat64 = method(DataView.prototype, 'setFloat64')
const getUint16 = method(DataView.prototype, 'getUint16')
const getUint32 = method(DataView.prototype, 'getUint32')
const getFloat64 = method(DataView.prototype, 'getFloat64')
const bufferLength = getter(ArrayBuffer.prototype, 'byteLength')
const bufferResizable = getter(ArrayBuffer.prototype, 'resizable')
const bufferMax = getter(ArrayBuffer.prototype, 'maxByteLength')
const bufferDetached = getter(ArrayBuffer.prototype, 'detached')
const sharedLength = typeof SharedArrayBuffer === 'function' ? getter(SharedArrayBuffer.prototype, 'byteLength') : null
const mapSize = getter(Map.prototype, 'size')
const mapGet = method(Map.prototype, 'get')
const mapSet = method(Map.prototype, 'set')
const mapEntries = method(Map.prototype, 'entries')
const mapIteratorNext = method(getPrototypeOf(new Map().entries()) as object, 'next')
const setSize = getter(Set.prototype, 'size')
const setAdd = method(Set.prototype, 'add')
const setValues = method(Set.prototype, 'values')
const setIteratorNext = method(getPrototypeOf(new Set().values()) as object, 'next')
const regexpSource = getter(RegExp.prototype, 'source')
const regexpFlags = getter(RegExp.prototype, 'flags')!
const booleanValue = Boolean.prototype.valueOf
const numberValue = Number.prototype.valueOf
const bigintValue = BigInt.prototype.valueOf
const stringValue = String.prototype.valueOf
const dateTime = Date.prototype.getTime
const weakMapHas = WeakMap.prototype.has
const weakSetHas = WeakSet.prototype.has
const weakRefDeref = typeof WeakRef === 'function' ? WeakRef.prototype.deref : null
const objectTag = Object.prototype.toString

type Revive = (root: unknown, placeholders: readonly [object, unknown][]) => unknown
type WriteHost = (object: object) => unknown

let brand: symbol | null = null
let revive: Revive | null = null
let writeHost: WriteHost | null = null

function failure(message: string): Error {
  const DOMExceptionClass = (globalThis as { DOMException?: new (message: string, name: string) => Error }).DOMException
  return DOMExceptionClass ? new DOMExceptionClass(message, 'DataCloneError') : new TypeError(message)
}

function data(value: unknown): PropertyDescriptor {
  return { __proto__: null, value, writable: true, enumerable: true, configurable: true } as PropertyDescriptor
}

function branded(read: ((this: unknown, ...args: never[]) => unknown) | null | undefined, value: object, ...args: unknown[]): boolean {
  if (!read) return false
  try {
    apply(read as (...a: unknown[]) => unknown, value, args)
    return true
  } catch {
    return false
  }
}

function carriesBrand(object: object, symbol: symbol): boolean {
  for (let at: object | null = object; at !== null; at = getPrototypeOf(at) as object | null) {
    const found = getOwnPropertyDescriptor(at, symbol)
    if (found) return hasOwn(found, 'value') && typeof found.value === 'function'
  }
  return false
}

function inherits(value: object, proto: object): boolean {
  for (let at = getPrototypeOf(value); at !== null; at = getPrototypeOf(at)) if (at === proto) return true
  return false
}

function isArrayBuffer(value: object): value is ArrayBuffer {
  return branded(bufferLength, value)
}

function viewIndex(value: object): number {
  const kind = viewKind ? callOn(value, viewKind) : undefined
  if (typeof kind === 'string') return hasOwn(VIEW_INDEX, kind) ? VIEW_INDEX[kind]! : -1
  return branded(viewLength, value) ? VIEW_INDEX['DataView']! : -1
}

class CloneWriter {
  #bytes = new Bytes(256)
  #view = new View(callOn(this.#bytes, typedBuffer) as ArrayBuffer)
  #length = 0

  #reserve(more: number): void {
    const capacity = callOn(this.#bytes, typedLength) as number
    if (this.#length + more <= capacity) return
    const grown = new Bytes(max(capacity * 2, this.#length + more))
    callOn(grown, typedSet, callOn(this.#bytes, typedSlice, 0, this.#length))
    this.#bytes = grown
    this.#view = new View(callOn(grown, typedBuffer) as ArrayBuffer)
  }

  byte(value: number): void {
    this.#reserve(1)
    this.#bytes[this.#length++] = value
  }

  u32(value: number): void {
    this.#reserve(4)
    callOn(this.#view, setUint32, this.#length, value, true)
    this.#length += 4
  }

  f64(value: number): void {
    this.#reserve(8)
    callOn(this.#view, setFloat64, this.#length, value, true)
    this.#length += 8
  }

  string(value: string): void {
    this.u32(value.length)
    this.#reserve(value.length * 2)
    for (let i = 0; i < value.length; i++) {
      callOn(this.#view, setUint16, this.#length, callOn(value, charCodeAt, i), true)
      this.#length += 2
    }
  }

  raw(bytes: Uint8Array): void {
    const length = callOn(bytes, typedLength) as number
    this.u32(length)
    this.#reserve(length)
    callOn(this.#bytes, typedSet, bytes, this.#length)
    this.#length += length
  }

  done(): Uint8Array {
    return callOn(this.#bytes, typedSlice, 0, this.#length) as Uint8Array
  }
}

class CloneReader {
  readonly #bytes: Uint8Array
  readonly #view: DataView
  readonly #length: number
  #at = 0

  constructor(bytes: Uint8Array) {
    this.#bytes = bytes
    this.#length = callOn(bytes, typedLength) as number
    this.#view = new View(callOn(bytes, typedBuffer) as ArrayBuffer, callOn(bytes, typedOffset) as number, this.#length)
  }

  #need(count: number): void {
    if (this.#at + count > this.#length) throw failure('The serialized data is truncated.')
  }

  byte(): number {
    this.#need(1)
    return this.#bytes[this.#at++]!
  }

  u32(): number {
    this.#need(4)
    const value = callOn(this.#view, getUint32, this.#at, true) as number
    this.#at += 4
    return value
  }

  f64(): number {
    this.#need(8)
    const value = callOn(this.#view, getFloat64, this.#at, true) as number
    this.#at += 8
    return value
  }

  string(): string {
    const length = this.u32()
    this.#need(length * 2)
    let out = ''
    for (let start = 0; start < length; start += 4096) {
      const units: number[] = []
      const end = min(length, start + 4096)
      for (let i = start; i < end; i++) defineProperty(units, i - start, data(callOn(this.#view, getUint16, this.#at + i * 2, true)))
      out += apply(fromCharCode, undefined, units)
    }
    this.#at += length * 2
    return out
  }

  raw(): Uint8Array {
    const length = this.u32()
    this.#need(length)
    const out = callOn(this.#bytes, typedSlice, this.#at, this.#at + length) as Uint8Array
    this.#at += length
    return out
  }
}

type Memory = Map<object, number>

function write(out: CloneWriter, value: unknown, memory: Memory): void {
  if (value === undefined) return out.byte(Tag.Undefined)
  if (value === null) return out.byte(Tag.Null)
  if (value === true) return out.byte(Tag.True)
  if (value === false) return out.byte(Tag.False)
  if (typeof value === 'number') {
    out.byte(Tag.Number)
    return out.f64(value)
  }
  if (typeof value === 'bigint') {
    out.byte(Tag.BigInt)
    return out.string(callOn(value, bigintToString) as string)
  }
  if (typeof value === 'string') {
    out.byte(Tag.String)
    return out.string(value)
  }
  if (typeof value === 'symbol') throw failure('A symbol could not be cloned.')
  if (typeof value === 'function') throw failure('A function could not be cloned.')
  const object = value as object
  const seen = callOn(memory, mapGet, object) as number | undefined
  if (seen !== undefined) {
    out.byte(Tag.Reference)
    return out.u32(seen)
  }
  callOn(memory, mapSet, object, callOn(memory, mapSize!))
  writeObject(out, object, memory)
}

function writeObject(out: CloneWriter, object: object, memory: Memory): void {
  if (branded(booleanValue, object)) {
    out.byte(Tag.BooleanObject)
    return out.byte(callOn(object, booleanValue) ? 1 : 0)
  }
  if (branded(numberValue, object)) {
    out.byte(Tag.NumberObject)
    return out.f64(callOn(object, numberValue) as number)
  }
  if (branded(bigintValue, object)) {
    out.byte(Tag.BigIntObject)
    return out.string(callOn(callOn(object, bigintValue), bigintToString) as string)
  }
  if (branded(stringValue, object)) {
    out.byte(Tag.StringObject)
    return out.string(callOn(object, stringValue) as string)
  }
  if (branded(dateTime, object)) {
    out.byte(Tag.Date)
    return out.f64(callOn(object, dateTime) as number)
  }
  if (branded(regexpSource, object) && object !== RegExpMaker.prototype) {
    out.byte(Tag.RegExp)
    out.string(callOn(object, regexpSource!) as string)
    return out.string(callOn(object, regexpFlags) as string)
  }
  if (isArrayBuffer(object)) return writeBuffer(out, object)
  if (sharedLength && branded(sharedLength, object)) throw failure('A SharedArrayBuffer could not be cloned.')
  if (isView(object)) return writeView(out, object, memory)
  if (branded(mapSize, object)) {
    out.byte(Tag.Map)
    const entries: [unknown, unknown][] = []
    const iterator = callOn(object, mapEntries)
    for (let step = callOn(iterator, mapIteratorNext) as IteratorResult<[unknown, unknown]>; !step.done; step = callOn(iterator, mapIteratorNext) as typeof step) {
      defineProperty(entries, entries.length, data(step.value))
    }
    out.u32(entries.length)
    for (let i = 0; i < entries.length; i++) {
      write(out, entries[i]![0], memory)
      write(out, entries[i]![1], memory)
    }
    return
  }
  if (branded(setSize, object)) {
    out.byte(Tag.Set)
    const items: unknown[] = []
    const iterator = callOn(object, setValues)
    for (let step = callOn(iterator, setIteratorNext) as IteratorResult<unknown>; !step.done; step = callOn(iterator, setIteratorNext) as typeof step) {
      defineProperty(items, items.length, data(step.value))
    }
    out.u32(items.length)
    for (let i = 0; i < items.length; i++) write(out, items[i], memory)
    return
  }
  if (inherits(object, ErrorProto)) return writeError(out, object as Error)
  if (brand && writeHost && carriesBrand(object, brand)) {
    const payload = writeHost(object)
    out.byte(Tag.Host)
    return write(out, payload, memory)
  }
  if (isUncloneable(object)) throw failure(`${callOn(callOn(object, objectTag), stringSlice, 8, -1) as string} object could not be cloned.`)
  if (isArray(object)) {
    out.byte(Tag.Array)
    out.u32(object.length)
  } else {
    out.byte(Tag.Object)
  }
  writeProperties(out, object, memory)
}

function isUncloneable(object: object): boolean {
  return inherits(object, PromiseProto) || branded(weakMapHas, object, {}) || branded(weakSetHas, object, {}) || branded(weakRefDeref, object)
}

function writeProperties(out: CloneWriter, object: object, memory: Memory): void {
  const all = ownKeys(object)
  const keys: string[] = []
  for (let i = 0; i < all.length; i++) {
    const key = all[i]!
    const found = typeof key === 'string' ? getOwnPropertyDescriptor(object, key) : undefined
    if (found && hasOwn(found, 'enumerable') && found.enumerable === true) defineProperty(keys, keys.length, data(key))
  }
  out.u32(keys.length)
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i]!
    out.string(key)
    write(out, (object as Record<string, unknown>)[key], memory)
  }
}

function writeBuffer(out: CloneWriter, buffer: ArrayBuffer): void {
  if (bufferDetached && callOn(buffer, bufferDetached)) throw failure('An ArrayBuffer is detached and could not be cloned.')
  if (bufferResizable && callOn(buffer, bufferResizable)) {
    out.byte(Tag.ResizableArrayBuffer)
    out.f64(bufferMax ? (callOn(buffer, bufferMax) as number) : (callOn(buffer, bufferLength!) as number))
  } else {
    out.byte(Tag.ArrayBuffer)
  }
  out.raw(new Bytes(buffer))
}

function writeView(out: CloneWriter, view: ArrayBufferView, memory: Memory): void {
  const index = viewIndex(view)
  if (index < 0) throw failure('An ArrayBufferView of an unknown kind could not be cloned.')
  const dataView = VIEWS[index] === 'DataView'
  const buffer = callOn(view, dataView ? viewBuffer : typedBuffer) as ArrayBuffer
  out.byte(Tag.View)
  out.byte(index)
  write(out, buffer, memory)
  out.f64(callOn(view, dataView ? viewOffset : typedOffset) as number)
  const tracking = !dataView && !!bufferResizable && callOn(buffer, bufferResizable) === true
  out.f64(tracking ? -1 : (callOn(view, dataView ? viewLength : typedLength) as number))
}

function own(object: object, key: string): unknown {
  for (let at: object | null = object; at !== null; at = getPrototypeOf(at)) {
    const found = getOwnPropertyDescriptor(at, key)
    if (found) return hasOwn(found, 'value') ? found.value : undefined
  }
  return undefined
}

function writeError(out: CloneWriter, error: Error): void {
  out.byte(Tag.Error)
  const name = own(error, 'name')
  out.string(typeof name === 'string' && hasOwn(ERROR_MAKERS, name) ? name : 'Error')
  const message = getOwnPropertyDescriptor(error, 'message')
  if (message && hasOwn(message, 'value')) {
    out.byte(1)
    out.string(typeof message.value === 'string' ? message.value : StringOf(message.value))
  } else {
    out.byte(0)
  }
}

function read(input: CloneReader, memory: unknown[], hosts: [object, unknown][]): unknown {
  const tag = input.byte()
  switch (tag) {
    case Tag.Undefined:
      return undefined
    case Tag.Null:
      return null
    case Tag.True:
      return true
    case Tag.False:
      return false
    case Tag.Number:
      return input.f64()
    case Tag.BigInt:
      return BigIntOf(input.string())
    case Tag.String:
      return input.string()
    case Tag.Reference: {
      const index = input.u32()
      if (index >= memory.length) throw failure('The serialized data refers to an object it does not hold.')
      return memory[index]
    }
    default:
      return readObject(tag, input, memory, hosts)
  }
}

function readObject(tag: number, input: CloneReader, memory: unknown[], hosts: [object, unknown][]): unknown {
  const at = memory.length
  defineProperty(memory, at, data(undefined))
  const keep = <T>(value: T): T => {
    memory[at] = value
    return value
  }
  switch (tag) {
    case Tag.BooleanObject:
      return keep(ObjectOf(input.byte() === 1))
    case Tag.NumberObject:
      return keep(ObjectOf(input.f64()))
    case Tag.BigIntObject:
      return keep(ObjectOf(BigIntOf(input.string())))
    case Tag.StringObject:
      return keep(ObjectOf(input.string()))
    case Tag.Date:
      return keep(new DateMaker(input.f64()))
    case Tag.RegExp: {
      const source = input.string()
      return keep(new RegExpMaker(source, input.string()))
    }
    case Tag.ArrayBuffer:
      return keep(callOn(input.raw(), typedBuffer) as ArrayBuffer)
    case Tag.ResizableArrayBuffer: {
      const most = input.f64()
      const bytes = input.raw()
      const length = callOn(bytes, typedLength) as number
      const buffer = new Buffer(length, { maxByteLength: most })
      callOn(new Bytes(buffer), typedSet, bytes)
      return keep(buffer)
    }
    case Tag.View: {
      const index = input.byte()
      const name = VIEWS[index]
      const buffer = read(input, memory, hosts) as ArrayBuffer
      const offset = input.f64()
      const length = input.f64()
      const Maker = VIEW_MAKERS[index]
      if (!Maker) throw failure(`${StringOf(name)} is not available here.`)
      return keep(length < 0 ? new Maker(buffer, offset) : new Maker(buffer, offset, length))
    }
    case Tag.Map: {
      const map = keep(new MapMaker<unknown, unknown>())
      const count = input.u32()
      for (let i = 0; i < count; i++) {
        const key = read(input, memory, hosts)
        callOn(map, mapSet, key, read(input, memory, hosts))
      }
      return map
    }
    case Tag.Set: {
      const set = keep(new SetMaker<unknown>())
      const count = input.u32()
      for (let i = 0; i < count; i++) callOn(set, setAdd, read(input, memory, hosts))
      return set
    }
    case Tag.Error: {
      const name = input.string()
      const Maker = hasOwn(ERROR_MAKERS, name) ? ERROR_MAKERS[name]! : ERROR_MAKERS['Error']!
      const error = keep(construct(ObjectOf, [], Maker) as Error)
      if (input.byte() === 1) defineProperty(error, 'message', { __proto__: null, value: input.string(), writable: true, enumerable: false, configurable: true } as PropertyDescriptor)
      return error
    }
    case Tag.Host: {
      const placeholder = keep({})
      defineProperty(hosts, hosts.length, data([placeholder, read(input, memory, hosts)]))
      return placeholder
    }
    case Tag.Array: {
      const array: unknown[] = keep([])
      defineProperty(array, 'length', { __proto__: null, value: input.u32() } as PropertyDescriptor)
      readProperties(input, array, memory, hosts)
      return array
    }
    case Tag.Object:
      return readProperties(input, keep({}), memory, hosts)
    default:
      throw failure(`The serialized data has an unknown tag ${tag}.`)
  }
}

function readProperties(input: CloneReader, target: object, memory: unknown[], hosts: [object, unknown][]): object {
  const count = input.u32()
  for (let i = 0; i < count; i++) {
    const key = input.string()
    defineProperty(target, key, data(read(input, memory, hosts)))
  }
  return target
}

export const StructuredClone = {
  hooks(symbol: symbol, reviver: Revive, writer: WriteHost): void {
    brand = symbol
    revive = reviver
    writeHost = writer
  },

  serialize(value: unknown): Uint8Array {
    const out = new CloneWriter()
    out.byte(VERSION)
    write(out, value, new MapMaker())
    return out.done()
  },

  deserialize(bytes: Uint8Array): unknown {
    const input = new CloneReader(bytes)
    if (input.byte() !== VERSION) throw failure('The serialized data is of an unknown version.')
    const hosts: [object, unknown][] = []
    const root = read(input, [], hosts)
    if (hosts.length === 0) return root
    if (!revive) throw failure('No platform objects can be revived in this realm.')
    return revive(root, hosts)
  },
}
