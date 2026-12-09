import { DOMException } from '../exception'

export type Bytes = Uint8Array<ArrayBuffer>

export const USAGES = ['encrypt', 'decrypt', 'sign', 'verify', 'deriveKey', 'deriveBits', 'wrapKey', 'unwrapKey', 'encapsulateKey', 'encapsulateBits', 'decapsulateKey', 'decapsulateBits'] as const
export type KeyUsage = (typeof USAGES)[number]
export const FORMATS = ['raw', 'spki', 'pkcs8', 'jwk'] as const
export type KeyFormat = (typeof FORMATS)[number]

export class Failure {
  constructor(
    readonly method: string,
    readonly iface = 'SubtleCrypto',
  ) {}

  type(what: string): TypeError {
    return new TypeError(`Failed to execute '${this.method}' on '${this.iface}': ${what}`)
  }
}

export function dom(name: string, message: string): DOMException {
  return new DOMException(message, name)
}

const byteLength = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength')!.get!
const resizable = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'resizable')?.get
const typedArrayTag = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag)!.get!

function plain(buffer: unknown): buffer is ArrayBuffer {
  try {
    byteLength.call(buffer)
  } catch {
    return false
  }
  return !resizable?.call(buffer)
}

export function isBufferSource(value: unknown): value is ArrayBuffer | ArrayBufferView {
  return plain(value) || ArrayBuffer.isView(value)
}

export function bufferSource(value: unknown, failure: Failure, what: string): ArrayBuffer | ArrayBufferView {
  if (plain(value)) return value
  if (ArrayBuffer.isView(value) && plain(value.buffer)) return value
  throw failure.type(`${what} is not of type '(ArrayBuffer or ArrayBufferView)'.`)
}

export function copy(source: ArrayBuffer | ArrayBufferView): Bytes {
  const buffer = ArrayBuffer.isView(source) ? (source.buffer as ArrayBuffer) : source
  if (byteLength.call(buffer) === 0) return new Uint8Array(0)
  if (ArrayBuffer.isView(source)) return new Uint8Array(buffer, source.byteOffset, source.byteLength).slice()
  return new Uint8Array(buffer).slice()
}

export function string(value: unknown): string {
  if (typeof value === 'symbol') throw new TypeError('Cannot convert a Symbol value to a string')
  return String(value)
}

export function enforceRange(value: unknown, max: number, failure: Failure, what: string): number {
  const number = +(value as number)
  if (!Number.isFinite(number)) throw failure.type(`${what} is not a finite number.`)
  const integer = Math.trunc(number)
  if (integer < 0 || integer > max) throw failure.type(`${what} is outside the range [0, ${max}].`)
  return integer === 0 ? 0 : integer
}

export function identifier(value: unknown): object | string {
  return (typeof value === 'object' && value !== null) || typeof value === 'function' ? value : string(value)
}

export function sequence(value: unknown, failure: Failure, what: string): unknown[] {
  if ((typeof value !== 'object' || value === null) && typeof value !== 'function') throw failure.type(`${what} cannot be converted to a sequence.`)
  const iterator = (value as { [Symbol.iterator]?: unknown })[Symbol.iterator]
  if (typeof iterator !== 'function') throw failure.type(`${what} cannot be converted to a sequence.`)
  return Array.from({ [Symbol.iterator]: () => iterator.call(value) as Iterator<unknown> })
}

export function keyUsages(value: unknown, failure: Failure): KeyUsage[] {
  return sequence(value, failure, 'The provided value').map((item) => {
    const usage = string(item)
    if (!(USAGES as readonly string[]).includes(usage)) throw failure.type(`The provided value '${usage}' is not a valid enum value of type KeyUsage.`)
    return usage as KeyUsage
  })
}

export function keyFormat(value: unknown, failure: Failure): KeyFormat {
  const format = string(value)
  if (!(FORMATS as readonly string[]).includes(format)) throw failure.type(`The provided value '${format}' is not a valid enum value of type KeyFormat.`)
  return format as KeyFormat
}

export function typedArrayName(value: unknown): string | undefined {
  if (!ArrayBuffer.isView(value)) return undefined
  try {
    return typedArrayTag.call(value)
  } catch {
    return undefined
  }
}

export function isTypedUint8(value: unknown): value is Uint8Array {
  return typedArrayName(value) === 'Uint8Array'
}

export function arrayBufferView(value: unknown, failure: Failure, what: string): ArrayBufferView {
  if (ArrayBuffer.isView(value) && plain(value.buffer)) return value
  throw failure.type(`${what} is not of type 'ArrayBufferView'.`)
}

export function dictionary(value: unknown, failure: Failure, what: string): Record<string, unknown> {
  if (value === undefined || value === null) return {}
  if (typeof value !== 'object' && typeof value !== 'function') throw failure.type(`${what} is not an object.`)
  return value as Record<string, unknown>
}
