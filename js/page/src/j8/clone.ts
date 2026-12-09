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

const ERRORS = ['Error', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError'] as const

type Revive = (root: unknown, placeholders: readonly [object, unknown][]) => unknown
type WriteHost = (object: object) => unknown

let brand: symbol | null = null
let revive: Revive | null = null
let writeHost: WriteHost | null = null

function failure(message: string): Error {
  const DOMExceptionClass = (globalThis as { DOMException?: new (message: string, name: string) => Error }).DOMException
  return DOMExceptionClass ? new DOMExceptionClass(message, 'DataCloneError') : new TypeError(message)
}

function getter(proto: object, name: PropertyKey): ((this: unknown) => unknown) | null {
  return (Object.getOwnPropertyDescriptor(proto, name)?.get as ((this: unknown) => unknown) | undefined) ?? null
}

function branded(read: ((this: unknown) => unknown) | null | undefined, value: object): boolean {
  if (!read) return false
  try {
    read.call(value)
    return true
  } catch {
    return false
  }
}

const typedArrayProto = Object.getPrototypeOf(Int8Array.prototype) as object
const viewKind = getter(typedArrayProto, Symbol.toStringTag)
const bufferLength = getter(ArrayBuffer.prototype, 'byteLength')
const sharedLength = typeof SharedArrayBuffer === 'function' ? getter(SharedArrayBuffer.prototype, 'byteLength') : null
const mapSize = getter(Map.prototype, 'size')
const setSize = getter(Set.prototype, 'size')

function isArrayBuffer(value: object): value is ArrayBuffer {
  return branded(bufferLength, value)
}

function viewName(value: ArrayBufferView): (typeof VIEWS)[number] | null {
  const kind = viewKind?.call(value)
  if (typeof kind === 'string') return (VIEWS as readonly string[]).includes(kind) ? (kind as (typeof VIEWS)[number]) : null
  return value instanceof DataView ? 'DataView' : null
}

class CloneWriter {
  #bytes = new Uint8Array(256)
  #view = new DataView(this.#bytes.buffer)
  #length = 0

  #reserve(more: number): void {
    if (this.#length + more <= this.#bytes.length) return
    const grown = new Uint8Array(Math.max(this.#bytes.length * 2, this.#length + more))
    grown.set(this.#bytes.subarray(0, this.#length))
    this.#bytes = grown
    this.#view = new DataView(grown.buffer)
  }

  byte(value: number): void {
    this.#reserve(1)
    this.#bytes[this.#length++] = value
  }

  u32(value: number): void {
    this.#reserve(4)
    this.#view.setUint32(this.#length, value, true)
    this.#length += 4
  }

  f64(value: number): void {
    this.#reserve(8)
    this.#view.setFloat64(this.#length, value, true)
    this.#length += 8
  }

  string(value: string): void {
    this.u32(value.length)
    this.#reserve(value.length * 2)
    for (let i = 0; i < value.length; i++) {
      this.#view.setUint16(this.#length, value.charCodeAt(i), true)
      this.#length += 2
    }
  }

  raw(bytes: Uint8Array): void {
    this.u32(bytes.length)
    this.#reserve(bytes.length)
    this.#bytes.set(bytes, this.#length)
    this.#length += bytes.length
  }

  done(): Uint8Array {
    return this.#bytes.slice(0, this.#length)
  }
}

class CloneReader {
  readonly #bytes: Uint8Array
  readonly #view: DataView
  #at = 0

  constructor(bytes: Uint8Array) {
    this.#bytes = bytes
    this.#view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  }

  #need(count: number): void {
    if (this.#at + count > this.#bytes.length) throw failure('The serialized data is truncated.')
  }

  byte(): number {
    this.#need(1)
    return this.#bytes[this.#at++]!
  }

  u32(): number {
    this.#need(4)
    const value = this.#view.getUint32(this.#at, true)
    this.#at += 4
    return value
  }

  f64(): number {
    this.#need(8)
    const value = this.#view.getFloat64(this.#at, true)
    this.#at += 8
    return value
  }

  string(): string {
    const length = this.u32()
    this.#need(length * 2)
    let out = ''
    for (let start = 0; start < length; start += 4096) {
      const units: number[] = []
      for (let i = start; i < Math.min(length, start + 4096); i++) units.push(this.#view.getUint16(this.#at + i * 2, true))
      out += String.fromCharCode(...units)
    }
    this.#at += length * 2
    return out
  }

  raw(): Uint8Array {
    const length = this.u32()
    this.#need(length)
    const out = this.#bytes.slice(this.#at, this.#at + length)
    this.#at += length
    return out
  }
}

function write(out: CloneWriter, value: unknown, memory: Map<object, number>): void {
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
    return out.string(value.toString())
  }
  if (typeof value === 'string') {
    out.byte(Tag.String)
    return out.string(value)
  }
  if (typeof value === 'symbol') throw failure(`${String(value)} could not be cloned.`)
  if (typeof value === 'function') throw failure(`${(value as { name?: string }).name || 'function'} could not be cloned.`)
  const object = value as object
  const seen = memory.get(object)
  if (seen !== undefined) {
    out.byte(Tag.Reference)
    return out.u32(seen)
  }
  memory.set(object, memory.size)
  writeObject(out, object, memory)
}

function writeObject(out: CloneWriter, object: object, memory: Map<object, number>): void {
  if (branded(Boolean.prototype.valueOf, object)) {
    out.byte(Tag.BooleanObject)
    return out.byte(Boolean.prototype.valueOf.call(object) ? 1 : 0)
  }
  if (branded(Number.prototype.valueOf, object)) {
    out.byte(Tag.NumberObject)
    return out.f64(Number.prototype.valueOf.call(object))
  }
  if (branded(BigInt.prototype.valueOf, object)) {
    out.byte(Tag.BigIntObject)
    return out.string(BigInt.prototype.valueOf.call(object).toString())
  }
  if (branded(String.prototype.valueOf, object)) {
    out.byte(Tag.StringObject)
    return out.string(String.prototype.valueOf.call(object))
  }
  if (branded(Date.prototype.getTime, object)) {
    out.byte(Tag.Date)
    return out.f64(Date.prototype.getTime.call(object))
  }
  if (object instanceof RegExp) {
    out.byte(Tag.RegExp)
    out.string(object.source)
    return out.string(object.flags)
  }
  if (isArrayBuffer(object)) return writeBuffer(out, object)
  if (sharedLength && branded(sharedLength, object)) throw failure('A SharedArrayBuffer could not be cloned.')
  if (ArrayBuffer.isView(object)) return writeView(out, object, memory)
  if (branded(mapSize, object)) {
    out.byte(Tag.Map)
    const entries = [...(object as Map<unknown, unknown>)]
    out.u32(entries.length)
    for (const [key, item] of entries) {
      write(out, key, memory)
      write(out, item, memory)
    }
    return
  }
  if (branded(setSize, object)) {
    out.byte(Tag.Set)
    const items = [...(object as Set<unknown>)]
    out.u32(items.length)
    for (const item of items) write(out, item, memory)
    return
  }
  if (object instanceof Error) return writeError(out, object)
  if (brand && writeHost && typeof (object as Record<symbol, unknown>)[brand] === 'function') {
    const payload = writeHost(object)
    out.byte(Tag.Host)
    return write(out, payload, memory)
  }
  if (isUncloneable(object)) throw failure(`${Object.prototype.toString.call(object).slice(8, -1)} object could not be cloned.`)
  if (Array.isArray(object)) {
    out.byte(Tag.Array)
    out.u32(object.length)
  } else {
    out.byte(Tag.Object)
  }
  writeProperties(out, object, memory)
}

function isUncloneable(object: object): boolean {
  return object instanceof Promise || object instanceof WeakMap || object instanceof WeakSet || (typeof WeakRef === 'function' && object instanceof WeakRef)
}

function writeProperties(out: CloneWriter, object: object, memory: Map<object, number>): void {
  const keys = Object.keys(object)
  out.u32(keys.length)
  for (const key of keys) {
    out.string(key)
    write(out, (object as Record<string, unknown>)[key], memory)
  }
}

function writeBuffer(out: CloneWriter, buffer: ArrayBuffer): void {
  const resizable = buffer as ArrayBuffer & { detached?: boolean; resizable?: boolean; maxByteLength?: number }
  if (resizable.detached) throw failure('An ArrayBuffer is detached and could not be cloned.')
  if (resizable.resizable) {
    out.byte(Tag.ResizableArrayBuffer)
    out.f64(resizable.maxByteLength ?? buffer.byteLength)
  } else {
    out.byte(Tag.ArrayBuffer)
  }
  out.raw(new Uint8Array(buffer))
}

function writeView(out: CloneWriter, view: ArrayBufferView, memory: Map<object, number>): void {
  const name = viewName(view)
  if (name === null) throw failure('An ArrayBufferView of an unknown kind could not be cloned.')
  out.byte(Tag.View)
  out.byte(VIEWS.indexOf(name))
  write(out, view.buffer, memory)
  out.f64(view.byteOffset)
  const tracking = name !== 'DataView' && (view.buffer as ArrayBuffer & { resizable?: boolean }).resizable === true
  out.f64(tracking ? -1 : name === 'DataView' ? view.byteLength : (view as unknown as { length: number }).length)
}

function writeError(out: CloneWriter, error: Error): void {
  out.byte(Tag.Error)
  const name = String((error as { name?: unknown }).name)
  out.string((ERRORS as readonly string[]).includes(name) ? name : 'Error')
  const message = Object.getOwnPropertyDescriptor(error, 'message')
  if (message && 'value' in message) {
    out.byte(1)
    out.string(String(message.value))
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
      return BigInt(input.string())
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
  memory.push(undefined)
  const keep = <T>(value: T): T => {
    memory[at] = value
    return value
  }
  switch (tag) {
    case Tag.BooleanObject:
      return keep(Object(input.byte() === 1))
    case Tag.NumberObject:
      return keep(Object(input.f64()))
    case Tag.BigIntObject:
      return keep(Object(BigInt(input.string())))
    case Tag.StringObject:
      return keep(Object(input.string()))
    case Tag.Date:
      return keep(new Date(input.f64()))
    case Tag.RegExp: {
      const source = input.string()
      return keep(new RegExp(source, input.string()))
    }
    case Tag.ArrayBuffer:
      return keep(input.raw().buffer)
    case Tag.ResizableArrayBuffer: {
      const max = input.f64()
      const bytes = input.raw()
      const Buffer = ArrayBuffer as unknown as new (length: number, options: { maxByteLength: number }) => ArrayBuffer
      const buffer = new Buffer(bytes.length, { maxByteLength: max })
      new Uint8Array(buffer).set(bytes)
      return keep(buffer)
    }
    case Tag.View: {
      const name = VIEWS[input.byte()]
      const buffer = read(input, memory, hosts) as ArrayBuffer
      const offset = input.f64()
      const length = input.f64()
      const Ctor = name ? (globalThis as unknown as Record<string, new (buffer: ArrayBuffer, offset: number, length?: number) => object>)[name] : undefined
      if (!Ctor) throw failure(`${String(name)} is not available here.`)
      return keep(length < 0 ? new Ctor(buffer, offset) : new Ctor(buffer, offset, length))
    }
    case Tag.Map: {
      const map = keep(new Map<unknown, unknown>())
      const count = input.u32()
      for (let i = 0; i < count; i++) {
        const key = read(input, memory, hosts)
        map.set(key, read(input, memory, hosts))
      }
      return map
    }
    case Tag.Set: {
      const set = keep(new Set<unknown>())
      const count = input.u32()
      for (let i = 0; i < count; i++) set.add(read(input, memory, hosts))
      return set
    }
    case Tag.Error: {
      const name = input.string()
      const Ctor = (globalThis as unknown as Record<string, ErrorConstructor>)[(ERRORS as readonly string[]).includes(name) ? name : 'Error'] ?? Error
      const error = keep(Object.create(Ctor.prototype) as Error)
      if (input.byte() === 1) Object.defineProperty(error, 'message', { value: input.string(), writable: true, configurable: true })
      return error
    }
    case Tag.Host: {
      const placeholder = keep({})
      hosts.push([placeholder, read(input, memory, hosts)])
      return placeholder
    }
    case Tag.Array: {
      const array = keep(new Array<unknown>(input.u32()))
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
    Object.defineProperty(target, key, { value: read(input, memory, hosts), writable: true, enumerable: true, configurable: true })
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
    write(out, value, new Map())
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
