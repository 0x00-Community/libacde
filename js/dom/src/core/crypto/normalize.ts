import { isCryptoKey } from './key'
import { bufferSource, copy, dictionary, dom, enforceRange, type Failure, identifier, isTypedUint8, string } from './idl'

type Kind = 'string' | 'buffer' | 'hash' | 'bigint' | 'key' | 'octet' | 'short' | 'long'
type Member = readonly [name: string, kind: Kind, required: boolean]
type Dictionary = readonly Member[]

export type Op = 'encrypt' | 'decrypt' | 'sign' | 'verify' | 'digest' | 'generateKey' | 'deriveBits' | 'importKey' | 'wrapKey' | 'unwrapKey' | 'get key length'

export interface Normalized {
  name: string
  [member: string]: unknown
}

const ALGORITHM: Dictionary = []
const HASHED: Dictionary = [['hash', 'hash', true]]
const RSA_KEY_GEN: Dictionary = [['modulusLength', 'long', true], ['publicExponent', 'bigint', true], ['hash', 'hash', true]]
const CURVE: Dictionary = [['namedCurve', 'string', true]]
const AES_LENGTH: Dictionary = [['length', 'short', true]]
const HMAC: Dictionary = [['hash', 'hash', true], ['length', 'long', false]]
const ECDH_DERIVE: Dictionary = [['public', 'key', true]]

const RSA = ['RSASSA-PKCS1-v1_5', 'RSA-PSS', 'RSA-OAEP']
const AES = ['AES-CTR', 'AES-CBC', 'AES-GCM', 'AES-KW']

function each(names: readonly string[], type: Dictionary): Record<string, Dictionary> {
  return Object.fromEntries(names.map((name) => [name, type]))
}

const CIPHERS: Record<string, Dictionary> = {
  'RSA-OAEP': [['label', 'buffer', false]],
  'AES-CTR': [['counter', 'buffer', true], ['length', 'octet', true]],
  'AES-CBC': [['iv', 'buffer', true]],
  'AES-GCM': [['additionalData', 'buffer', false], ['iv', 'buffer', true], ['tagLength', 'octet', false]],
}

const SIGNERS: Record<string, Dictionary> = {
  'RSASSA-PKCS1-v1_5': ALGORITHM,
  'RSA-PSS': [['saltLength', 'long', true]],
  ECDSA: HASHED,
  Ed25519: ALGORITHM,
  HMAC: ALGORITHM,
}

const REGISTRY: Record<Op, Record<string, Dictionary>> = {
  encrypt: CIPHERS,
  decrypt: CIPHERS,
  sign: SIGNERS,
  verify: SIGNERS,
  digest: each(['SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'], ALGORITHM),
  generateKey: { ...each(RSA, RSA_KEY_GEN), ...each(['ECDSA', 'ECDH'], CURVE), ...each(['Ed25519', 'X25519'], ALGORITHM), ...each(AES, AES_LENGTH), HMAC },
  deriveBits: {
    ECDH: ECDH_DERIVE,
    X25519: ECDH_DERIVE,
    HKDF: [['hash', 'hash', true], ['info', 'buffer', true], ['salt', 'buffer', true]],
    PBKDF2: [['hash', 'hash', true], ['iterations', 'long', true], ['salt', 'buffer', true]],
  },
  importKey: {
    ...each(RSA, HASHED),
    ...each(['ECDSA', 'ECDH'], CURVE),
    ...each(['Ed25519', 'X25519', ...AES, 'HKDF', 'PBKDF2'], ALGORITHM),
    HMAC,
  },
  wrapKey: { 'AES-KW': ALGORITHM },
  unwrapKey: { 'AES-KW': ALGORITHM },
  'get key length': { ...each(AES, AES_LENGTH), HMAC, HKDF: ALGORITHM, PBKDF2: ALGORITHM },
}

function lower(text: string): string {
  return text.replace(/[A-Z]/g, (c) => c.toLowerCase())
}

function convert(value: unknown, kind: Kind, failure: Failure, what: string): unknown {
  switch (kind) {
    case 'string':
      return string(value)
    case 'buffer':
      return bufferSource(value, failure, what)
    case 'hash':
      return identifier(value)
    case 'bigint':
      if (!isTypedUint8(value)) throw failure.type(`${what} is not of type 'Uint8Array'.`)
      return value
    case 'key':
      if (!isCryptoKey(value)) throw failure.type(`${what} is not of type 'CryptoKey'.`)
      return value
    case 'octet':
      return enforceRange(value, 0xff, failure, what)
    case 'short':
      return enforceRange(value, 0xffff, failure, what)
    case 'long':
      return enforceRange(value, 0xffffffff, failure, what)
  }
}

function toDictionary(value: unknown, members: Dictionary, failure: Failure): Normalized {
  const object = dictionary(value, failure, 'Algorithm')
  const name = object.name
  if (name === undefined) throw failure.type("Algorithm: required member 'name' is undefined.")
  const result: Normalized = { name: string(name) }
  for (const [member, kind, required] of members) {
    const given = object[member]
    if (given === undefined) {
      if (required) throw failure.type(`Algorithm: required member '${member}' is undefined.`)
      continue
    }
    result[member] = convert(given, kind, failure, `Algorithm: member '${member}'`)
  }
  return result
}

export function normalize(op: Op, algorithm: object | string, failure: Failure): Normalized {
  const alg = typeof algorithm === 'string' ? { name: algorithm } : algorithm
  const registered = REGISTRY[op]
  const initial = toDictionary(alg, ALGORITHM, failure)
  const wanted = lower(initial.name)
  const name = Object.keys(registered).find((key) => lower(key) === wanted)
  if (name === undefined) throw dom('NotSupportedError', `Algorithm: Unrecognized name ${initial.name}`)
  const members = registered[name]!
  const result = toDictionary(alg, members, failure)
  result.name = name
  for (const [member, kind] of members) {
    if (!(member in result)) continue
    if (kind === 'buffer') result[member] = copy(result[member] as ArrayBuffer | ArrayBufferView)
    else if (kind === 'bigint') result[member] = new Uint8Array(result[member] as Uint8Array)
    else if (kind === 'hash') result[member] = normalize('digest', result[member] as object | string, failure)
  }
  return result
}

export function supports(op: Op, name: string): boolean {
  return name in REGISTRY[op]
}
