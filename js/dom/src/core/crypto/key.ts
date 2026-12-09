import { illegal, KEY, tag } from '../host'
import { type Bytes, type KeyUsage, USAGES } from './idl'

export type KeyType = 'public' | 'private' | 'secret'

export interface KeyAlgorithm {
  readonly name: string
  readonly [member: string]: unknown
}

export interface KeyState {
  readonly type: KeyType
  extractable: boolean
  readonly algorithm: KeyAlgorithm
  usages: readonly KeyUsage[]
  readonly material: Bytes
  algorithmCache?: object
  usagesCache?: KeyUsage[]
}

let pending: KeyState | null = null
let read: (key: CryptoKey) => KeyState

function reflect(value: unknown): unknown {
  if (ArrayBuffer.isView(value)) return new Uint8Array(value as Uint8Array)
  if (typeof value === 'object' && value !== null) {
    const out: Record<string, unknown> = {}
    for (const [name, member] of Object.entries(value)) out[name] = reflect(member)
    return out
  }
  return value
}

export class CryptoKey {
  readonly #state: KeyState

  constructor(...key: unknown[]) {
    illegal(key[0])
    this.#state = pending!
    pending = null
  }

  static {
    read = (key) => key.#state
  }

  static #of(self: unknown): KeyState {
    if (typeof self !== 'object' || self === null || !(#state in self)) throw new TypeError('Illegal invocation')
    return (self as CryptoKey).#state
  }

  get type(): KeyType {
    return CryptoKey.#of(this).type
  }

  get extractable(): boolean {
    return CryptoKey.#of(this).extractable
  }

  get algorithm(): object {
    const state = CryptoKey.#of(this)
    return (state.algorithmCache ??= reflect(state.algorithm) as object)
  }

  get usages(): object {
    const state = CryptoKey.#of(this)
    return (state.usagesCache ??= [...state.usages])
  }
}
tag(CryptoKey)
for (const name of ['type', 'extractable', 'algorithm', 'usages']) {
  Object.defineProperty(CryptoKey.prototype, name, { ...Object.getOwnPropertyDescriptor(CryptoKey.prototype, name), enumerable: true })
}

export function isCryptoKey(value: unknown): value is CryptoKey {
  try {
    read(value as CryptoKey)
    return true
  } catch {
    return false
  }
}

export function stateOf(key: CryptoKey): KeyState {
  return read(key)
}

export function normalizeUsages(usages: readonly string[]): KeyUsage[] {
  return USAGES.filter((usage) => usages.includes(usage))
}

export function intersect(usages: readonly string[], allowed: readonly KeyUsage[]): KeyUsage[] {
  return USAGES.filter((usage) => allowed.includes(usage) && usages.includes(usage))
}

export function makeKey(type: KeyType, extractable: boolean, algorithm: KeyAlgorithm, usages: readonly KeyUsage[], material: Bytes): CryptoKey {
  pending = { type, extractable, algorithm, usages, material }
  return new CryptoKey(KEY)
}

export type KeyRecord = readonly [type: KeyType, extractable: boolean, algorithm: KeyAlgorithm, usages: readonly KeyUsage[], material: Bytes]

export function keyRecord(key: CryptoKey): KeyRecord {
  const state = read(key)
  return [state.type, state.extractable, state.algorithm, [...state.usages], state.material.slice()]
}

export function fromRecord(record: readonly unknown[]): CryptoKey {
  const [type, extractable, algorithm, usages, material] = record as KeyRecord
  return makeKey(type, extractable, algorithm, usages, material)
}
