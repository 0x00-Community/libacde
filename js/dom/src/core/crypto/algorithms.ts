import { QuotaExceededError } from '../exception'
import { host } from '../host'
import { type Bytes, dom, type KeyFormat, type KeyUsage } from './idl'
import { checkKty, checkOps, checkUse, type Jwk, jwkBytes, member } from './jwk'
import { type CryptoKey, type KeyAlgorithm, keyHandle, type KeyType, makeKey, type SealedKey, stateOf } from './key'
import type { Normalized } from './normalize'

export interface CryptoKeyPair {
  privateKey: CryptoKey
  publicKey: CryptoKey
}

export interface Made extends SealedKey {
  readonly length?: number
  readonly modulusLength?: number
  readonly publicExponent?: Bytes
}

interface MadePair {
  readonly publicKey: Made
  readonly privateKey: Made
}

export type Fields = Record<string, unknown>

export interface Algorithm {
  generate?(alg: Normalized, usages: readonly KeyUsage[]): Fields
  checkImport(format: KeyFormat, data: Bytes | Jwk, alg: Normalized, extractable: boolean, usages: readonly KeyUsage[]): Bytes
  importFields(alg: Normalized): Fields
  keyAlgorithm(alg: Normalized, made: Made): KeyAlgorithm
  exportFields?(key: CryptoKey): Fields
  encryption?(op: 'encrypt' | 'decrypt', alg: Normalized, key: CryptoKey): Fields
  wrapping?(alg: Normalized, key: CryptoKey): Fields
  signing?(op: 'sign' | 'verify', alg: Normalized, key: CryptoKey): Fields
  derivation?(alg: Normalized, key: CryptoKey, length: number | null): Fields
  length?(alg: Normalized): number | null
}

function refused(error: unknown): never {
  const code = (error as { code?: unknown })?.code
  if (code === 'QuotaExceededError') throw new QuotaExceededError((error as Error).message)
  if (typeof code === 'string') throw dom(code, (error as Error).message)
  throw error
}

export async function native<T>(op: string, request: Fields): Promise<T> {
  try {
    return (await host.crypto.run(op, request)) as T
  } catch (error) {
    refused(error)
  }
}

export async function digested(name: string, data: Uint8Array): Promise<ArrayBuffer> {
  try {
    return await host.crypto.digest(name, data)
  } catch (error) {
    refused(error)
  }
}

export async function generate(spec: Algorithm, alg: Normalized, extractable: boolean, usages: readonly KeyUsage[]): Promise<CryptoKey | CryptoKeyPair> {
  const fields = spec.generate!(alg, usages)
  const made = await native<Made | MadePair>('generate', { alg: alg.name, ...fields, extractable, usages })
  if ('sealed' in made) return makeKey(spec.keyAlgorithm(alg, made), made)
  return { privateKey: makeKey(spec.keyAlgorithm(alg, made.privateKey), made.privateKey), publicKey: makeKey(spec.keyAlgorithm(alg, made.publicKey), made.publicKey) }
}

export function importRequest(spec: Algorithm, alg: Normalized, format: KeyFormat, extractable: boolean, usages: readonly KeyUsage[]): Fields {
  return { alg: alg.name, format, ...spec.importFields(alg), extractable, usages }
}

function only(usages: readonly KeyUsage[], allowed: readonly KeyUsage[]): void {
  for (const usage of usages) {
    if (!allowed.includes(usage)) throw dom('SyntaxError', `Cannot create a key using the specified key usages.`)
  }
}

function requireType(key: CryptoKey, type: KeyType): void {
  if (stateOf(key).type !== type) throw dom('InvalidAccessError', `The key is not a ${type} key.`)
}

function hashName(algorithm: KeyAlgorithm | Normalized): string {
  return (algorithm.hash as { name: string }).name
}

function keyHash(key: CryptoKey): string {
  return hashName(stateOf(key).algorithm)
}

function unsupportedImport(name: string, format: KeyFormat): never {
  throw dom('NotSupportedError', `${name} keys cannot be imported in the ${format} format.`)
}

const AES_SIZES = [128, 192, 256]

function aes(name: string, suffix: string, allowed: readonly KeyUsage[], ops: Partial<Algorithm>): Algorithm {
  return {
    generate(alg, usages) {
      only(usages, allowed)
      if (!AES_SIZES.includes(alg.length as number)) throw dom('OperationError', 'AES key length must be 128, 192 or 256 bits.')
      return { length: alg.length }
    },
    checkImport(format, data, _alg, extractable, usages) {
      only(usages, allowed)
      if (format === 'raw') {
        if (!AES_SIZES.includes((data as Bytes).length * 8)) throw dom('DataError', 'AES key data must be 128, 192 or 256 bits.')
        return data as Bytes
      }
      if (format !== 'jwk') unsupportedImport(name, format)
      const jwk = data as Jwk
      checkKty(jwk, 'oct')
      const bytes = member(jwk, 'k')
      if (!AES_SIZES.includes(bytes.length * 8)) throw dom('DataError', 'AES key data must be 128, 192 or 256 bits.')
      if (jwk.alg !== undefined && jwk.alg !== `A${bytes.length * 8}${suffix}`) throw dom('DataError', `The JWK alg member must be A${bytes.length * 8}${suffix}.`)
      checkUse(jwk, 'enc', usages)
      checkOps(jwk, usages, extractable)
      return jwkBytes(jwk)
    },
    importFields: () => ({}),
    keyAlgorithm: (_alg, made) => ({ name, length: made.length! }),
    exportFields: () => ({}),
    length(alg) {
      const length = alg.length as number
      if (!AES_SIZES.includes(length)) throw dom('OperationError', 'AES key length must be 128, 192 or 256 bits.')
      return length
    },
    ...ops,
  }
}

const CIPHER: KeyUsage[] = ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey']

const BLOCK_BITS: Record<string, number> = { 'SHA-1': 512, 'SHA-256': 512, 'SHA-384': 1024, 'SHA-512': 1024 }
const HMAC_ALG: Record<string, string> = { 'SHA-1': 'HS1', 'SHA-256': 'HS256', 'SHA-384': 'HS384', 'SHA-512': 'HS512' }

const hmac: Algorithm = {
  generate(alg, usages) {
    only(usages, ['sign', 'verify'])
    const length = alg.length === undefined ? BLOCK_BITS[hashName(alg)]! : (alg.length as number)
    if (length === 0) throw dom('OperationError', 'HMAC key length must not be zero.')
    return { hash: hashName(alg), length }
  },
  checkImport(format, data, alg, extractable, usages) {
    if (alg.length === 0) throw dom('DataError', 'HMAC key length must not be zero.')
    only(usages, ['sign', 'verify'])
    const hash = hashName(alg)
    let bytes: Bytes
    let keyData: Bytes
    if (format === 'raw') bytes = keyData = data as Bytes
    else if (format === 'jwk') {
      const jwk = data as Jwk
      checkKty(jwk, 'oct')
      bytes = member(jwk, 'k')
      if (jwk.alg !== undefined && jwk.alg !== HMAC_ALG[hash]) throw dom('DataError', `The JWK alg member must be ${HMAC_ALG[hash]}.`)
      checkUse(jwk, 'sig', usages)
      checkOps(jwk, usages, extractable)
      keyData = jwkBytes(jwk)
    } else unsupportedImport('HMAC', format)
    const length = bytes.length * 8
    if (length === 0) throw dom('DataError', 'HMAC key data must not be empty.')
    if (alg.length !== undefined) {
      const wanted = alg.length as number
      if (wanted > length || wanted <= length - 8) throw dom('DataError', 'HMAC key length does not match the key data.')
    }
    return keyData
  },
  importFields: (alg) => ({ hash: hashName(alg), length: alg.length }),
  keyAlgorithm: (alg, made) => ({ name: 'HMAC', hash: { name: hashName(alg) }, length: made.length! }),
  exportFields: (key) => ({ hash: keyHash(key) }),
  length(alg) {
    if (alg.length === undefined) return BLOCK_BITS[hashName(alg)]!
    if (alg.length === 0) throw new TypeError('HMAC key length must not be zero.')
    return alg.length as number
  },
  signing: (_op, _alg, key) => ({ hash: keyHash(key) }),
}

function kdf(name: 'HKDF' | 'PBKDF2', fields: (alg: Normalized) => Fields): Algorithm {
  return {
    checkImport(format, data, _alg, extractable, usages) {
      if (format !== 'raw') throw dom('NotSupportedError', `${name} keys can only be imported in the raw format.`)
      only(usages, ['deriveKey', 'deriveBits'])
      if (extractable) throw dom('SyntaxError', `${name} keys cannot be extractable.`)
      return data as Bytes
    },
    importFields: () => ({}),
    keyAlgorithm: () => ({ name }),
    length: () => null,
    derivation(alg, _key, length) {
      if (length === null || length % 8 !== 0) throw dom('OperationError', `${name} needs a length that is a multiple of 8.`)
      return { hash: hashName(alg), length, ...fields(alg) }
    },
  }
}

const CURVE_BITS: Record<string, number> = { 'P-256': 256, 'P-384': 384, 'P-521': 528 }
const ECDSA_CURVE: Record<string, string> = { ES256: 'P-256', ES384: 'P-384', ES512: 'P-521' }

interface AsymmetricUsages {
  public: readonly KeyUsage[]
  private: readonly KeyUsage[]
}

function asymmetricImport(
  name: string,
  format: KeyFormat,
  data: Bytes | Jwk,
  usages: readonly KeyUsage[],
  allowed: AsymmetricUsages,
  raw: boolean,
  checkJwk: (jwk: Jwk) => void,
): Bytes {
  if (format === 'spki' || (format === 'raw' && raw)) {
    only(usages, allowed.public)
    return data as Bytes
  }
  if (format === 'pkcs8') {
    only(usages, allowed.private)
    return data as Bytes
  }
  if (format !== 'jwk') unsupportedImport(name, format)
  const jwk = data as Jwk
  only(usages, jwk.d !== undefined ? allowed.private : allowed.public)
  checkJwk(jwk)
  return jwkBytes(jwk)
}

function ec(name: 'ECDSA' | 'ECDH', allowed: AsymmetricUsages, ops: Partial<Algorithm>): Algorithm {
  const all = [...allowed.public, ...allowed.private]
  const curveOf = (alg: Normalized) => {
    const curve = alg.namedCurve as string
    if (!(curve in CURVE_BITS)) throw dom('NotSupportedError', `The curve ${curve} is not supported.`)
    return curve
  }
  return {
    generate(alg, usages) {
      only(usages, all)
      return { curve: curveOf(alg) }
    },
    checkImport(format, data, alg, extractable, usages) {
      const curve = curveOf(alg)
      return asymmetricImport(name, format, data, usages, allowed, true, (jwk) => {
        checkKty(jwk, 'EC')
        checkUse(jwk, name === 'ECDSA' ? 'sig' : 'enc', usages)
        checkOps(jwk, usages, extractable)
        if (jwk.crv !== curve) throw dom('DataError', `The JWK crv member must be ${curve}.`)
        if (name === 'ECDSA' && jwk.alg !== undefined) {
          const named = ECDSA_CURVE[jwk.alg]
          if (named === undefined || named !== curve) throw dom('DataError', `The JWK alg member does not match the curve ${curve}.`)
        }
        member(jwk, 'x')
        member(jwk, 'y')
        if (jwk.d !== undefined) member(jwk, 'd')
      })
    },
    importFields: (alg) => ({ curve: alg.namedCurve }),
    keyAlgorithm: (alg) => ({ name, namedCurve: alg.namedCurve as string }),
    exportFields: (key) => ({ curve: stateOf(key).algorithm.namedCurve }),
    ...ops,
  }
}

const ecdsa = ec('ECDSA', { public: ['verify'], private: ['sign'] }, {
  signing(op, alg, key) {
    requireType(key, op === 'sign' ? 'private' : 'public')
    return { curve: stateOf(key).algorithm.namedCurve, hash: hashName(alg) }
  },
})

function peer(alg: Normalized, key: CryptoKey, length: number | null, maximum: (publicKey: KeyAlgorithm) => number): CryptoKey {
  const publicKey = alg.public as CryptoKey
  const theirs = stateOf(publicKey)
  if (theirs.type !== 'public') throw dom('InvalidAccessError', 'The public member is not a public key.')
  if (theirs.algorithm.name !== alg.name) throw dom('InvalidAccessError', `The public key is not an ${alg.name} key.`)
  if (length !== null && length > maximum(theirs.algorithm)) throw dom('OperationError', 'The requested length is longer than the shared secret.')
  const mine = stateOf(key)
  if (mine.type !== 'private') throw dom('InvalidAccessError', 'The base key is not a private key.')
  if (theirs.algorithm.name !== mine.algorithm.name) throw dom('InvalidAccessError', 'The keys are for different algorithms.')
  return publicKey
}

function agreed(length: number | null): Fields {
  return length === null ? {} : { length }
}

const ecdh = ec('ECDH', { public: [], private: ['deriveKey', 'deriveBits'] }, {
  derivation(alg, key, length) {
    const publicKey = peer(alg, key, length, (theirs) => CURVE_BITS[theirs.namedCurve as string]!)
    const curve = stateOf(key).algorithm.namedCurve
    if (stateOf(publicKey).algorithm.namedCurve !== curve) throw dom('InvalidAccessError', 'The keys are on different curves.')
    return { curve, public: keyHandle(publicKey), ...agreed(length) }
  },
})

function okp(name: 'Ed25519' | 'X25519', allowed: AsymmetricUsages, ops: Partial<Algorithm>): Algorithm {
  const all = [...allowed.public, ...allowed.private]
  return {
    generate(_alg, usages) {
      only(usages, all)
      return {}
    },
    checkImport(format, data, _alg, extractable, usages) {
      return asymmetricImport(name, format, data, usages, allowed, true, (jwk) => {
        checkKty(jwk, 'OKP')
        if (jwk.crv !== name) throw dom('DataError', `The JWK crv member must be ${name}.`)
        if (name === 'Ed25519' && jwk.alg !== undefined && jwk.alg !== 'Ed25519' && jwk.alg !== 'EdDSA') throw dom('DataError', 'The JWK alg member must be Ed25519 or EdDSA.')
        checkUse(jwk, name === 'Ed25519' ? 'sig' : 'enc', usages)
        checkOps(jwk, usages, extractable)
        member(jwk, 'x')
        if (jwk.d !== undefined) member(jwk, 'd')
      })
    },
    importFields: () => ({}),
    keyAlgorithm: () => ({ name }),
    exportFields: () => ({}),
    ...ops,
  }
}

const ed25519 = okp('Ed25519', { public: ['verify'], private: ['sign'] }, {
  signing(op, _alg, key) {
    requireType(key, op === 'sign' ? 'private' : 'public')
    return {}
  },
})

const x25519 = okp('X25519', { public: [], private: ['deriveKey', 'deriveBits'] }, {
  derivation(alg, key, length) {
    const publicKey = peer(alg, key, length, () => 256)
    return { public: keyHandle(publicKey), ...agreed(length) }
  },
})

const RSA_JWK_ALG: Record<string, Record<string, string>> = {
  'RSASSA-PKCS1-v1_5': { 'SHA-1': 'RS1', 'SHA-256': 'RS256', 'SHA-384': 'RS384', 'SHA-512': 'RS512' },
  'RSA-PSS': { 'SHA-1': 'PS1', 'SHA-256': 'PS256', 'SHA-384': 'PS384', 'SHA-512': 'PS512' },
  'RSA-OAEP': { 'SHA-1': 'RSA-OAEP', 'SHA-256': 'RSA-OAEP-256', 'SHA-384': 'RSA-OAEP-384', 'SHA-512': 'RSA-OAEP-512' },
}

function bitLength(bytes: Uint8Array): number {
  const start = bytes.findIndex((b) => b !== 0)
  if (start < 0) return 0
  return (bytes.length - start - 1) * 8 + (32 - Math.clz32(bytes[start]!))
}

function exponentTooLarge(exponent: Uint8Array, modulusLength: number): boolean {
  const bits = bitLength(exponent)
  if (bits !== modulusLength) return bits > modulusLength
  const start = exponent.findIndex((b) => b !== 0)
  const rest = exponent.subarray(start)
  const top = 0xff >> ((8 - (modulusLength % 8)) % 8)
  return rest[0] === top && rest.subarray(1).every((b) => b === 0xff)
}

function validExponent(exponent: Uint8Array, modulusLength: number): boolean {
  if (modulusLength < 4 || bitLength(exponent) < 2 || (exponent[exponent.length - 1]! & 1) === 0) return false
  return !exponentTooLarge(exponent, modulusLength)
}

function rsa(name: 'RSASSA-PKCS1-v1_5' | 'RSA-PSS' | 'RSA-OAEP', allowed: AsymmetricUsages, ops: Partial<Algorithm>): Algorithm {
  const all = [...allowed.public, ...allowed.private]
  const use = name === 'RSA-OAEP' ? 'enc' : 'sig'
  const algs = RSA_JWK_ALG[name]!
  return {
    generate(alg, usages) {
      only(usages, all)
      const modulusLength = alg.modulusLength as number
      const publicExponent = alg.publicExponent as Bytes
      if (!validExponent(publicExponent, modulusLength)) throw dom('OperationError', 'The RSA key generation parameters are not valid.')
      return { modulusLength, publicExponent, hash: hashName(alg) }
    },
    checkImport(format, data, alg, extractable, usages) {
      const hash = hashName(alg)
      return asymmetricImport(name, format, data, usages, allowed, false, (jwk) => {
        checkKty(jwk, 'RSA')
        checkUse(jwk, use, usages)
        checkOps(jwk, usages, extractable)
        if (jwk.alg !== undefined) {
          const named = Object.keys(algs).find((h) => algs[h] === jwk.alg)
          if (named === undefined) throw dom('DataError', `The JWK alg member ${jwk.alg} is not valid for ${name}.`)
          if (named !== hash) throw dom('DataError', `The JWK alg member does not match the hash ${hash}.`)
        }
        member(jwk, 'n')
        member(jwk, 'e')
        if (jwk.d !== undefined) {
          if (jwk.oth !== undefined) throw dom('DataError', 'RSA keys with more than two primes are not supported.')
          for (const part of ['d', 'p', 'q', 'dp', 'dq', 'qi'] as const) member(jwk, part)
        }
      })
    },
    importFields: (alg) => ({ hash: hashName(alg) }),
    keyAlgorithm: (alg, made) => ({
      name,
      modulusLength: made.modulusLength ?? (alg.modulusLength as number),
      publicExponent: made.publicExponent ?? (alg.publicExponent as Bytes),
      hash: { name: hashName(alg) },
    }),
    exportFields: (key) => ({ hash: keyHash(key) }),
    ...ops,
  }
}

function rsaSigner(fields: (alg: Normalized) => Fields): Partial<Algorithm> {
  return {
    signing(op, alg, key) {
      requireType(key, op === 'sign' ? 'private' : 'public')
      return { hash: keyHash(key), ...fields(alg) }
    },
  }
}

const SIGNING = { public: ['verify'], private: ['sign'] } as const satisfies AsymmetricUsages

function aesCipher(fields: (alg: Normalized) => Fields): Partial<Algorithm> {
  return { encryption: (_op, alg) => fields(alg) }
}

const ALGORITHMS: Record<string, Algorithm> = {
  'AES-CTR': aes('AES-CTR', 'CTR', CIPHER, aesCipher((alg) => ({ counter: alg.counter, length: alg.length }))),
  'AES-CBC': aes('AES-CBC', 'CBC', CIPHER, aesCipher((alg) => ({ iv: alg.iv }))),
  'AES-GCM': aes('AES-GCM', 'GCM', CIPHER, aesCipher((alg) => ({ iv: alg.iv, additionalData: alg.additionalData, tagLength: alg.tagLength ?? 128 }))),
  'AES-KW': aes('AES-KW', 'KW', ['wrapKey', 'unwrapKey'], { wrapping: () => ({}) }),
  HMAC: hmac,
  HKDF: kdf('HKDF', (alg) => ({ salt: alg.salt, info: alg.info })),
  PBKDF2: kdf('PBKDF2', (alg) => ({ salt: alg.salt, iterations: alg.iterations })),
  ECDSA: ecdsa,
  ECDH: ecdh,
  Ed25519: ed25519,
  X25519: x25519,
  'RSASSA-PKCS1-v1_5': rsa('RSASSA-PKCS1-v1_5', SIGNING, rsaSigner(() => ({}))),
  'RSA-PSS': rsa('RSA-PSS', SIGNING, rsaSigner((alg) => ({ saltLength: alg.saltLength }))),
  'RSA-OAEP': rsa('RSA-OAEP', { public: ['encrypt', 'wrapKey'], private: ['decrypt', 'unwrapKey'] }, {
    encryption(op, alg, key) {
      requireType(key, op === 'encrypt' ? 'public' : 'private')
      return { hash: keyHash(key), label: alg.label }
    },
  }),
}

export function algorithm(name: string): Algorithm {
  return ALGORITHMS[name]!
}

