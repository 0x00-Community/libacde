import { Blob, blobBytes, File } from './blob'
import { CryptoKey, fromRecord, isCryptoKey, keyRecord } from './crypto/key'
import { Event, EventTarget } from './event'
import { DOMException } from './exception'
import { host } from './host'

const CLONE = Symbol('clone')
const isArray = Array.isArray
const defineProperty = Object.defineProperty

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
  Object.defineProperty(cls.prototype, CLONE, {
    configurable: true,
    value(this: T) {
      if (storing && options.storable === false) throw new DOMException(`${kind} object could not be cloned.`, 'DataCloneError')
      return [kind, ...write(this)]
    },
  })
  revivers.set(kind, revive)
}

interface Sealed {
  owns(value: object): boolean
  write(value: object): readonly unknown[]
}

const sealed = new Map<string, Sealed>()

export function sealedSerializable<T extends object>(
  cls: { prototype: T },
  kind: string,
  owns: (value: object) => value is T,
  write: (value: T) => readonly unknown[],
  revive: (payload: Payload) => object,
): void {
  Object.defineProperty(cls.prototype, CLONE, {
    value() {
      throw new DOMException(`${kind} object could not be cloned.`, 'DataCloneError')
    },
  })
  sealed.set(kind, { owns, write: write as (value: object) => readonly unknown[] })
  revivers.set(kind, revive)
}

function writeHost(object: object): unknown {
  for (const [kind, entry] of sealed) {
    if (entry.owns(object)) return [kind, ...entry.write(object)]
  }
  const writer = (object as Record<symbol, unknown>)[CLONE]
  if (typeof writer !== 'function') throw new DOMException('The object could not be cloned.', 'DataCloneError')
  const payload = writer.call(object) as unknown
  if (!isArray(payload)) throw new DOMException('The object could not be cloned.', 'DataCloneError')
  const length = payload.length
  const kind = String(payload[0])
  if (sealed.has(kind)) throw new DOMException('The object could not be cloned.', 'DataCloneError')
  const copy: unknown[] = []
  defineProperty(copy, 0, { value: kind, writable: true, enumerable: true, configurable: true })
  for (let i = 1; i < length; i++) defineProperty(copy, i, { value: payload[i], writable: true, enumerable: true, configurable: true })
  return copy
}

export function unserializable(cls: { prototype: object; name: string }): void {
  Object.defineProperty(cls.prototype, CLONE, {
    configurable: true,
    value(this: object) {
      throw new DOMException(`${Object.prototype.toString.call(this).slice(8, -1)} object could not be cloned.`, 'DataCloneError')
    },
  })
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
