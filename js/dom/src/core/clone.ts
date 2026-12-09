import { Blob, blobBytes, File } from './blob'
import { CryptoKey, fromRecord, isCryptoKey, keyRecord } from './crypto/key'
import { Event, EventTarget } from './event'
import { DOMException } from './exception'
import { host } from './host'

const CLONE = Symbol('clone')
const isArray = Array.isArray
const defineProperty = Object.defineProperty
const { apply, getPrototypeOf } = Reflect
const weakMapGet = WeakMap.prototype.get
const weakMapSet = WeakMap.prototype.set
const toString = String

type Writer = (this: object) => unknown

const writers = new WeakMap<object, Writer>()

function brand(cls: { prototype: object }, writer: Writer, configurable: boolean): void {
  defineProperty(cls.prototype, CLONE, { configurable, value: writer })
  apply(weakMapSet, writers, [cls.prototype, writer])
}

function writerOf(object: object): Writer | undefined {
  for (let at: object | null = object; at !== null; at = getPrototypeOf(at) as object | null) {
    const writer = apply(weakMapGet, writers, [at]) as Writer | undefined
    if (writer) return writer
  }
  return undefined
}

type Payload = readonly unknown[]

const revivers = new Map<string, (payload: Payload) => object>()
let storing = false

export function forStorage<T>(run: () => T): T {
  const was = storing
  storing = true
  try {
    return run()
  } finally {
    storing = was
  }
}

export function serializable<T extends object>(
  cls: { prototype: T },
  kind: string,
  write: (value: T) => unknown[],
  revive: (payload: Payload) => object,
  options: { storable?: boolean } = {},
): void {
  brand(cls, function (this: object) {
    if (storing && options.storable === false) throw new DOMException(`${kind} object could not be cloned.`, 'DataCloneError')
    return [kind, ...write(this as T)]
  }, true)
  revivers.set(kind, revive)
}

interface Sealed {
  readonly kind: string
  readonly owns: (value: object) => boolean
  readonly write: (value: object) => readonly unknown[]
}

const sealed: Sealed[] = []

function sealedKind(kind: string): boolean {
  for (let i = 0; i < sealed.length; i++) if (sealed[i]!.kind === kind) return true
  return false
}

function listed(kind: string, payload: readonly unknown[], from: number): unknown[] {
  const copy: unknown[] = []
  defineProperty(copy, 0, { value: kind, writable: true, enumerable: true, configurable: true })
  for (let i = from; i < payload.length; i++) defineProperty(copy, i - from + 1, { value: payload[i], writable: true, enumerable: true, configurable: true })
  return copy
}

export function sealedSerializable<T extends object>(
  cls: { prototype: T },
  kind: string,
  owns: (value: object) => value is T,
  write: (value: T) => readonly unknown[],
  revive: (payload: Payload) => object,
): void {
  brand(cls, () => {
    throw new DOMException(`${kind} object could not be cloned.`, 'DataCloneError')
  }, false)
  defineProperty(sealed, sealed.length, { value: Object.freeze({ __proto__: null, kind, owns, write: write as (value: object) => readonly unknown[] }) })
  revivers.set(kind, revive)
}

function writeHost(object: object): unknown {
  for (let i = 0; i < sealed.length; i++) {
    const entry = sealed[i]!
    if (entry.owns(object)) return listed(entry.kind, entry.write(object), 0)
  }
  const writer = writerOf(object)
  if (!writer) throw new DOMException('The object could not be cloned.', 'DataCloneError')
  const payload = apply(writer, object, []) as unknown
  if (!isArray(payload)) throw new DOMException('The object could not be cloned.', 'DataCloneError')
  const kind = toString(payload[0])
  if (sealedKind(kind)) throw new DOMException('The object could not be cloned.', 'DataCloneError')
  return listed(kind, payload, 1)
}

export function unserializable(cls: { prototype: object; name: string }): void {
  brand(cls, function (this: object) {
    throw new DOMException(`${Object.prototype.toString.call(this).slice(8, -1)} object could not be cloned.`, 'DataCloneError')
  }, true)
}

function revive(payload: unknown): object {
  const list = payload as Payload
  const reviver = revivers.get(String(list?.[0]))
  if (!reviver) throw new DOMException('Unknown platform object in a clone.', 'DataCloneError')
  return reviver(list.slice(1))
}

function reviveAll(root: unknown, pairs: readonly [object, unknown][]): unknown {
  const made = new Map<object, object>()
  for (const [placeholder, payload] of pairs) made.set(placeholder, revive(payload))
  const seen = new Set<object>()
  const fix = (value: unknown): unknown => {
    if (value === null || typeof value !== 'object') return value
    const replacement = made.get(value)
    if (replacement) return replacement
    visit(value)
    return value
  }
  const visit = (object: object): void => {
    if (seen.has(object) || ArrayBuffer.isView(object) || object instanceof ArrayBuffer || object instanceof Date || object instanceof RegExp) return
    seen.add(object)
    if (object instanceof Map) {
      const entries = [...object].map(([k, v]) => [fix(k), fix(v)] as const)
      object.clear()
      for (const [k, v] of entries) object.set(k, v)
      return
    }
    if (object instanceof Set) {
      const values = [...object].map(fix)
      object.clear()
      for (const v of values) object.add(v)
      return
    }
    for (const key of Reflect.ownKeys(object)) {
      const descriptor = Object.getOwnPropertyDescriptor(object, key)
      if (!descriptor || !('value' in descriptor)) continue
      const next = fix(descriptor.value)
      if (next !== descriptor.value) (object as Record<PropertyKey, unknown>)[key] = next
    }
  }
  return fix(root)
}

export function installClone(): void {
  serializable(File, 'File', (f) => [blobBytes(f).slice(), f.type, f.name, f.lastModified], ([bytes, type, name, lastModified]) =>
    new File([bytes as Uint8Array], name as string, { type: type as string, lastModified: lastModified as number }))
  serializable(Blob, 'Blob', (b) => [blobBytes(b).slice(), b.type], ([bytes, type]) => new Blob([bytes as Uint8Array], { type: type as string }))
  sealedSerializable(CryptoKey, 'CryptoKey', isCryptoKey, keyRecord, fromRecord)
  unserializable(EventTarget)
  unserializable(Event)
  host.cloneHooks?.(CLONE, reviveAll, writeHost)
}
