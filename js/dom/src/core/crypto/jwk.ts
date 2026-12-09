import { TextDecoder, TextEncoder } from '../encoding'
import { type Bytes, dictionary, dom, type Failure, type KeyUsage, sequence, string } from './idl'

export interface OtherPrime {
  d?: string
  r?: string
  t?: string
}

export interface Jwk {
  alg?: string
  crv?: string
  d?: string
  dp?: string
  dq?: string
  e?: string
  ext?: boolean
  k?: string
  key_ops?: string[]
  kty?: string
  n?: string
  oth?: OtherPrime[]
  p?: string
  q?: string
  qi?: string
  use?: string
  x?: string
  y?: string
}

const STRINGS = ['alg', 'crv', 'd', 'dp', 'dq', 'e', 'ext', 'k', 'key_ops', 'kty', 'n', 'oth', 'p', 'q', 'qi', 'use', 'x', 'y'] as const

function otherPrime(value: unknown, failure: Failure): OtherPrime {
  const object = dictionary(value, failure, 'RsaOtherPrimesInfo')
  const out: OtherPrime = {}
  for (const member of ['d', 'r', 't'] as const) {
    const given = object[member]
    if (given !== undefined) out[member] = string(given)
  }
  return out
}

export function toJwk(value: unknown, failure: Failure): Jwk {
  const object = dictionary(value, failure, 'JsonWebKey')
  const out: Record<string, unknown> = {}
  for (const member of STRINGS) {
    const given = object[member]
    if (given === undefined) continue
    if (member === 'ext') out.ext = Boolean(given)
    else if (member === 'key_ops') out.key_ops = sequence(given, failure, "JsonWebKey: member 'key_ops'").map(string)
    else if (member === 'oth') out.oth = sequence(given, failure, "JsonWebKey: member 'oth'").map((item) => otherPrime(item, failure))
    else out[member] = string(given)
  }
  return out as Jwk
}

export function toObject(jwk: Jwk): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const member of STRINGS) {
    const value = jwk[member]
    if (value === undefined) continue
    out[member] = Array.isArray(value) ? value.map((item) => (typeof item === 'object' ? { ...item } : item)) : value
  }
  return out
}

const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_'
const VALUES = new Map([...ALPHABET].map((c, i) => [c, i]))

export function encode(bytes: Uint8Array): string {
  let out = ''
  for (let i = 0; i < bytes.length; i += 3) {
    const [a, b, c] = [bytes[i]!, bytes[i + 1], bytes[i + 2]]
    const n = (a << 16) | ((b ?? 0) << 8) | (c ?? 0)
    out += ALPHABET[n >> 18]! + ALPHABET[(n >> 12) & 63]!
    if (b !== undefined) out += ALPHABET[(n >> 6) & 63]!
    if (c !== undefined) out += ALPHABET[n & 63]!
  }
  return out
}

export function decode(text: string, member: string): Bytes {
  if (text.length % 4 === 1) throw dom('DataError', `The JWK member ${member} is not valid base64url.`)
  const out = new Uint8Array(Math.floor((text.length * 3) / 4))
  let bits = 0
  let count = 0
  let at = 0
  for (const c of text) {
    const value = VALUES.get(c)
    if (value === undefined) throw dom('DataError', `The JWK member ${member} is not valid base64url.`)
    bits = (bits << 6) | value
    count += 6
    if (count >= 8) {
      count -= 8
      out[at++] = (bits >> count) & 0xff
    }
  }
  return out.subarray(0, at).slice()
}

export function member(jwk: Jwk, name: 'd' | 'dp' | 'dq' | 'e' | 'k' | 'n' | 'p' | 'q' | 'qi' | 'x' | 'y'): Bytes {
  const value = jwk[name]
  if (value === undefined) throw dom('DataError', `The JWK has no ${name} member.`)
  return decode(value, name)
}

export function checkKty(jwk: Jwk, kty: string): void {
  if (jwk.kty !== kty) throw dom('DataError', `The JWK kty member must be "${kty}".`)
}

export function checkUse(jwk: Jwk, use: 'sig' | 'enc', usages: readonly KeyUsage[]): void {
  if (usages.length > 0 && jwk.use !== undefined && jwk.use !== use) throw dom('DataError', `The JWK use member must be "${use}".`)
}

export function checkOps(jwk: Jwk, usages: readonly KeyUsage[], extractable: boolean): void {
  if (jwk.key_ops !== undefined) {
    if (new Set(jwk.key_ops).size !== jwk.key_ops.length) throw dom('DataError', 'The JWK key_ops member has duplicate entries.')
    for (const usage of usages) {
      if (!jwk.key_ops.includes(usage)) throw dom('DataError', `The JWK key_ops member does not allow ${usage}.`)
    }
  }
  if (jwk.ext === false && extractable) throw dom('DataError', 'The JWK is not extractable.')
}

const stringify = JSON.stringify
const parse = JSON.parse

export function jwkBytes(jwk: Jwk): Bytes {
  return new TextEncoder().encode(stringify(toObject(jwk))) as Bytes
}

export function parseJwk(bytes: Uint8Array, failure: Failure): Jwk {
  let result: unknown
  try {
    result = parse(new TextDecoder('utf-8').decode(bytes))
  } catch {
    throw dom('DataError', 'The unwrapped key is not a JSON Web Key.')
  }
  const jwk = toJwk(result, failure)
  if (jwk.kty === undefined) throw dom('DataError', 'The unwrapped JSON Web Key has no kty member.')
  return jwk
}
