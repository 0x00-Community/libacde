import { host } from '../host'
import { type Bytes, dom, type KeyFormat, type KeyUsage } from './idl'
import { checkKty, checkOps, checkUse, encode, type Jwk, member } from './jwk'
import { type CryptoKey, intersect, type KeyAlgorithm, type KeyType, makeKey, normalizeUsages, stateOf } from './key'
import type { Normalized } from './normalize'

export interface CryptoKeyPair {
  privateKey: CryptoKey
  publicKey: CryptoKey
}

export interface Algorithm {
  generate?(alg: Normalized, extractable: boolean, usages: readonly KeyUsage[]): Promise<CryptoKey | CryptoKeyPair>
  import?(format: KeyFormat, data: Bytes | Jwk, alg: Normalized, extractable: boolean, usages: readonly KeyUsage[]): Promise<CryptoKey>
  export?(format: KeyFormat, key: CryptoKey): Promise<Bytes | Jwk>
  encrypt?(alg: Normalized, key: CryptoKey, data: Bytes): Promise<ArrayBuffer>
  decrypt?(alg: Normalized, key: CryptoKey, data: Bytes): Promise<ArrayBuffer>
  sign?(alg: Normalized, key: CryptoKey, data: Bytes): Promise<ArrayBuffer>
  verify?(alg: Normalized, key: CryptoKey, signature: Bytes, data: Bytes): Promise<boolean>
  deriveBits?(alg: Normalized, key: CryptoKey, length: number | null): Promise<ArrayBuffer>
  wrap?(alg: Normalized, key: CryptoKey, data: Bytes): Promise<ArrayBuffer>
  unwrap?(alg: Normalized, key: CryptoKey, data: Bytes): Promise<ArrayBuffer>
  length?(alg: Normalized): number | null
}

interface Imported {
  type: 'public' | 'private'
  key: Bytes
  modulusLength?: number
  publicExponent?: Bytes
}

interface Pair {
  public: Bytes
  private: Bytes
}

async function native<T>(op: string, request: Record<string, unknown>): Promise<T> {
  try {
    return (await host.crypto.run(op, request)) as T
  } catch (error) {
    const code = (error as { code?: unknown })?.code
    if (typeof code === 'string') throw dom(code, (error as Error).message)
    throw error
  }
}

function only(usages: readonly KeyUsage[], allowed: readonly KeyUsage[]): void {
  for (const usage of usages) {
    if (!allowed.includes(usage)) throw dom('SyntaxError', `Cannot create a key using the specified key usages.`)
  }
}

function none(usages: readonly KeyUsage[]): void {
  if (usages.length > 0) throw dom('SyntaxError', 'Cannot create a key using the specified key usages.')
}

function requireType(key: CryptoKey, type: KeyType): void {
  if (stateOf(key).type !== type) throw dom('InvalidAccessError', `The key is not a ${type} key.`)
}

function hashName(algorithm: KeyAlgorithm | Normalized): string {
  return (algorithm.hash as { name: string }).name
}

function material(key: CryptoKey): Bytes {
  return stateOf(key).material
}

function exported(key: CryptoKey, fields: Jwk): Jwk {
  const state = stateOf(key)
  return { ...fields, key_ops: [...state.usages], ext: state.extractable }
}

function truncate(bytes: Bytes, bits: number): Bytes {
  const out = bytes.slice(0, Math.ceil(bits / 8))
  const spare = (8 - (bits % 8)) % 8
  if (spare && out.length) out[out.length - 1]! &= 0xff << spare
  return out
}

function secret(name: string, length: number): Promise<Bytes> {
  return native<Bytes>('generate', { alg: name, length })
}

function aes(name: string, suffix: string, allowed: readonly KeyUsage[], ops: Partial<Algorithm>): Algorithm {
  const sizes = [128, 192, 256]
  return {
    async generate(alg, extractable, usages) {
      only(usages, allowed)
      const length = alg.length as number
      if (!sizes.includes(length)) throw dom('OperationError', 'AES key length must be 128, 192 or 256 bits.')
      const bytes = await secret(name, length)
      return makeKey('secret', extractable, { name, length }, normalizeUsages(usages), bytes)
    },
    async import(format, data, _alg, extractable, usages) {
      only(usages, allowed)
      let bytes: Bytes
      if (format === 'raw') {
        bytes = data as Bytes
        if (!sizes.includes(bytes.length * 8)) throw dom('DataError', 'AES key data must be 128, 192 or 256 bits.')
      } else if (format === 'jwk') {
        const jwk = data as Jwk
        checkKty(jwk, 'oct')
        bytes = member(jwk, 'k')
        if (!sizes.includes(bytes.length * 8)) throw dom('DataError', 'AES key data must be 128, 192 or 256 bits.')
        if (jwk.alg !== undefined && jwk.alg !== `A${bytes.length * 8}${suffix}`) throw dom('DataError', `The JWK alg member must be A${bytes.length * 8}${suffix}.`)
        checkUse(jwk, 'enc', usages)
        checkOps(jwk, usages, extractable)
      } else throw dom('NotSupportedError', `${name} keys cannot be imported in the ${format} format.`)
      return makeKey('secret', extractable, { name, length: bytes.length * 8 }, normalizeUsages(usages), bytes)
    },
    async export(format, key) {
      const bytes = material(key)
      if (format === 'raw') return bytes.slice()
      if (format === 'jwk') return exported(key, { kty: 'oct', k: encode(bytes), alg: `A${bytes.length * 8}${suffix}` })
      throw dom('NotSupportedError', `${name} keys cannot be exported in the ${format} format.`)
    },
    length(alg) {
      const length = alg.length as number
      if (!sizes.includes(length)) throw dom('OperationError', 'AES key length must be 128, 192 or 256 bits.')
      return length
    },
    ...ops,
  }
}

const CIPHER: KeyUsage[] = ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey']

function cipher(op: 'encrypt' | 'decrypt', fields: (alg: Normalized) => Record<string, unknown>) {
  return (alg: Normalized, key: CryptoKey, data: Bytes) => native<ArrayBuffer>(op, { alg: alg.name, key: material(key), data, ...fields(alg) })
}

const ctr = (alg: Normalized) => ({ counter: alg.counter, length: alg.length })
const cbc = (alg: Normalized) => ({ iv: alg.iv })
const gcm = (alg: Normalized) => ({ iv: alg.iv, additionalData: alg.additionalData, tagLength: alg.tagLength ?? 128 })

const BLOCK_BITS: Record<string, number> = { 'SHA-1': 512, 'SHA-256': 512, 'SHA-384': 1024, 'SHA-512': 1024 }
const HMAC_ALG: Record<string, string> = { 'SHA-1': 'HS1', 'SHA-256': 'HS256', 'SHA-384': 'HS384', 'SHA-512': 'HS512' }

const hmac: Algorithm = {
  async generate(alg, extractable, usages) {
    only(usages, ['sign', 'verify'])
    const hash = hashName(alg)
    const length = alg.length === undefined ? BLOCK_BITS[hash]! : (alg.length as number)
    if (length === 0) throw dom('OperationError', 'HMAC key length must not be zero.')
    const bytes = await secret('HMAC', length)
    return makeKey('secret', extractable, { name: 'HMAC', hash: { name: hash }, length }, normalizeUsages(usages), bytes)
  },
  async import(format, data, alg, extractable, usages) {
    if (alg.length === 0) throw dom('DataError', 'HMAC key length must not be zero.')
    only(usages, ['sign', 'verify'])
    const hash = hashName(alg)
    let bytes: Bytes
    if (format === 'raw') bytes = data as Bytes
    else if (format === 'jwk') {
      const jwk = data as Jwk
      checkKty(jwk, 'oct')
      bytes = member(jwk, 'k')
      if (jwk.alg !== undefined && jwk.alg !== HMAC_ALG[hash]) throw dom('DataError', `The JWK alg member must be ${HMAC_ALG[hash]}.`)
      checkUse(jwk, 'sig', usages)
      checkOps(jwk, usages, extractable)
    } else throw dom('NotSupportedError', `HMAC keys cannot be imported in the ${format} format.`)
    let length = bytes.length * 8
    if (length === 0) throw dom('DataError', 'HMAC key data must not be empty.')
    if (alg.length !== undefined) {
      const wanted = alg.length as number
      if (wanted > length || wanted <= length - 8) throw dom('DataError', 'HMAC key length does not match the key data.')
      length = wanted
    }
    return makeKey('secret', extractable, { name: 'HMAC', hash: { name: hash }, length }, normalizeUsages(usages), truncate(bytes, length))
  },
  async export(format, key) {
    const bytes = material(key)
    if (format === 'raw') return bytes.slice()
    if (format === 'jwk') return exported(key, { kty: 'oct', k: encode(bytes), alg: HMAC_ALG[hashName(stateOf(key).algorithm)] })
    throw dom('NotSupportedError', `HMAC keys cannot be exported in the ${format} format.`)
  },
  length(alg) {
    if (alg.length === undefined) return BLOCK_BITS[hashName(alg)]!
    if (alg.length === 0) throw new TypeError('HMAC key length must not be zero.')
    return alg.length as number
  },
  sign: (_alg, key, data) => native('sign', { alg: 'HMAC', hash: hashName(stateOf(key).algorithm), key: material(key), data }),
  verify: (_alg, key, signature, data) => native('verify', { alg: 'HMAC', hash: hashName(stateOf(key).algorithm), key: material(key), data, signature }),
}

function kdf(name: 'HKDF' | 'PBKDF2', fields: (alg: Normalized) => Record<string, unknown>): Algorithm {
  return {
    async import(format, data, _alg, extractable, usages) {
      if (format !== 'raw') throw dom('NotSupportedError', `${name} keys can only be imported in the raw format.`)
      only(usages, ['deriveKey', 'deriveBits'])
      if (extractable) throw dom('SyntaxError', `${name} keys cannot be extractable.`)
      return makeKey('secret', false, { name }, normalizeUsages(usages), data as Bytes)
    },
    length: () => null,
    async deriveBits(alg, key, length) {
      if (length === null || length % 8 !== 0) throw dom('OperationError', `${name} needs a length that is a multiple of 8.`)
      return native('derive', { alg: name, hash: hashName(alg), key: material(key), length, ...fields(alg) })
    },
  }
}

const CURVE_BITS: Record<string, number> = { 'P-256': 256, 'P-384': 384, 'P-521': 528 }
const ECDSA_CURVE: Record<string, string> = { ES256: 'P-256', ES384: 'P-384', ES512: 'P-521' }

interface AsymmetricUsages {
  public: readonly KeyUsage[]
  private: readonly KeyUsage[]
}

function pair(algorithm: KeyAlgorithm, keys: Pair, extractable: boolean, usages: readonly KeyUsage[], allowed: AsymmetricUsages): CryptoKeyPair {
  return {
    privateKey: makeKey('private', extractable, algorithm, intersect(usages, allowed.private), keys.private),
    publicKey: makeKey('public', true, algorithm, intersect(usages, allowed.public), keys.public),
  }
}

function asymmetricUsages(usages: readonly KeyUsage[], allowed: readonly KeyUsage[]): void {
  if (allowed.length === 0) none(usages)
  else only(usages, allowed)
}

function asymmetricExport(
  name: string,
  key: CryptoKey,
  format: KeyFormat,
  jwk: (fields: Record<string, Bytes>) => Jwk,
  request: Record<string, unknown>,
  raw = true,
): Promise<Bytes | Jwk> {
  const state = stateOf(key)
  if (format === 'spki') {
    requireType(key, 'public')
    return Promise.resolve(state.material.slice())
  }
  if (format === 'pkcs8') {
    requireType(key, 'private')
    return Promise.resolve(state.material.slice())
  }
  const base = { alg: name, format, type: state.type, key: state.material, ...request }
  if (format === 'raw' && raw) {
    requireType(key, 'public')
    return native<ArrayBuffer>('export', base).then((buffer) => new Uint8Array(buffer))
  }
  if (format === 'jwk') return native<Record<string, Bytes>>('export', base).then((fields) => exported(key, jwk(fields)))
  return Promise.reject(dom('NotSupportedError', `${name} keys cannot be exported in the ${format} format.`))
}

function ec(name: 'ECDSA' | 'ECDH', allowed: AsymmetricUsages, ops: Partial<Algorithm>): Algorithm {
  const all = [...allowed.public, ...allowed.private]
  return {
    async generate(alg, extractable, usages) {
      only(usages, all)
      const curve = alg.namedCurve as string
      if (!(curve in CURVE_BITS)) throw dom('NotSupportedError', `The curve ${curve} is not supported.`)
      const keys = await native<Pair>('generate', { alg: name, curve })
      return pair({ name, namedCurve: curve }, keys, extractable, usages, allowed)
    },
    async import(format, data, alg, extractable, usages) {
      const curve = alg.namedCurve as string
      if (!(curve in CURVE_BITS)) throw dom('NotSupportedError', `The curve ${curve} is not supported.`)
      const request: Record<string, unknown> = { alg: name, curve, format }
      if (format === 'spki' || format === 'raw') {
        asymmetricUsages(usages, allowed.public)
        request.keyData = data
      } else if (format === 'pkcs8') {
        only(usages, allowed.private)
        request.keyData = data
      } else if (format === 'jwk') {
        const jwk = data as Jwk
        asymmetricUsages(usages, jwk.d !== undefined ? allowed.private : allowed.public)
        checkKty(jwk, 'EC')
        checkUse(jwk, name === 'ECDSA' ? 'sig' : 'enc', usages)
        checkOps(jwk, usages, extractable)
        if (jwk.crv !== curve) throw dom('DataError', `The JWK crv member must be ${curve}.`)
        if (name === 'ECDSA' && jwk.alg !== undefined) {
          const named = ECDSA_CURVE[jwk.alg]
          if (named === undefined || named !== curve) throw dom('DataError', `The JWK alg member does not match the curve ${curve}.`)
        }
        request.x = member(jwk, 'x')
        request.y = member(jwk, 'y')
        if (jwk.d !== undefined) request.d = member(jwk, 'd')
      } else throw dom('NotSupportedError', `${name} keys cannot be imported in the ${format} format.`)
      const imported = await native<Imported>('import', request)
      return makeKey(imported.type, extractable, { name, namedCurve: curve }, normalizeUsages(usages), imported.key)
    },
    export(format, key) {
      const curve = stateOf(key).algorithm.namedCurve as string
      return asymmetricExport(name, key, format, (fields) => ({ kty: 'EC', crv: curve, x: encode(fields.x!), y: encode(fields.y!), ...(fields.d ? { d: encode(fields.d) } : {}) }), { curve })
    },
    ...ops,
  }
}

const ecdsa = ec('ECDSA', { public: ['verify'], private: ['sign'] }, {
  async sign(alg, key, data) {
    requireType(key, 'private')
    return native('sign', { alg: 'ECDSA', curve: stateOf(key).algorithm.namedCurve, hash: hashName(alg), key: material(key), data })
  },
  async verify(alg, key, signature, data) {
    requireType(key, 'public')
    return native('verify', { alg: 'ECDSA', curve: stateOf(key).algorithm.namedCurve, hash: hashName(alg), key: material(key), data, signature })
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

const ecdh = ec('ECDH', { public: [], private: ['deriveKey', 'deriveBits'] }, {
  async deriveBits(alg, key, length) {
    const publicKey = peer(alg, key, length, (theirs) => CURVE_BITS[theirs.namedCurve as string]!)
    const curve = stateOf(key).algorithm.namedCurve
    if (stateOf(publicKey).algorithm.namedCurve !== curve) throw dom('InvalidAccessError', 'The keys are on different curves.')
    return native('derive', { alg: 'ECDH', curve, key: material(key), public: material(publicKey), ...(length === null ? {} : { length }) })
  },
})

function okp(name: 'Ed25519' | 'X25519', allowed: AsymmetricUsages, ops: Partial<Algorithm>): Algorithm {
  const all = [...allowed.public, ...allowed.private]
  return {
    async generate(_alg, extractable, usages) {
      only(usages, all)
      const keys = await native<Pair>('generate', { alg: name })
      return pair({ name }, keys, extractable, usages, allowed)
    },
    async import(format, data, _alg, extractable, usages) {
      const request: Record<string, unknown> = { alg: name, format }
      if (format === 'spki' || format === 'raw') {
        asymmetricUsages(usages, allowed.public)
        request.keyData = data
      } else if (format === 'pkcs8') {
        only(usages, allowed.private)
        request.keyData = data
      } else if (format === 'jwk') {
        const jwk = data as Jwk
        asymmetricUsages(usages, jwk.d !== undefined ? allowed.private : allowed.public)
        checkKty(jwk, 'OKP')
        if (jwk.crv !== name) throw dom('DataError', `The JWK crv member must be ${name}.`)
        if (name === 'Ed25519' && jwk.alg !== undefined && jwk.alg !== 'Ed25519' && jwk.alg !== 'EdDSA') throw dom('DataError', 'The JWK alg member must be Ed25519 or EdDSA.')
        checkUse(jwk, name === 'Ed25519' ? 'sig' : 'enc', usages)
        checkOps(jwk, usages, extractable)
        request.x = member(jwk, 'x')
        if (jwk.d !== undefined) request.d = member(jwk, 'd')
      } else throw dom('NotSupportedError', `${name} keys cannot be imported in the ${format} format.`)
      const imported = await native<Imported>('import', request)
      return makeKey(imported.type, extractable, { name }, normalizeUsages(usages), imported.key)
    },
    export(format, key) {
      return asymmetricExport(name, key, format, (fields) => ({
        kty: 'OKP',
        crv: name,
        ...(name === 'Ed25519' ? { alg: 'Ed25519' } : {}),
        x: encode(fields.x!),
        ...(fields.d ? { d: encode(fields.d) } : {}),
      }), {})
    },
    ...ops,
  }
}

const ed25519 = okp('Ed25519', { public: ['verify'], private: ['sign'] }, {
  async sign(_alg, key, data) {
    requireType(key, 'private')
    return native('sign', { alg: 'Ed25519', key: material(key), data })
  },
  async verify(_alg, key, signature, data) {
    requireType(key, 'public')
    return native('verify', { alg: 'Ed25519', key: material(key), data, signature })
  },
})

const x25519 = okp('X25519', { public: [], private: ['deriveKey', 'deriveBits'] }, {
  async deriveBits(alg, key, length) {
    const publicKey = peer(alg, key, length, () => 256)
    return native('derive', { alg: 'X25519', key: material(key), public: material(publicKey), ...(length === null ? {} : { length }) })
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

function minimal(bytes: Uint8Array): Bytes {
  const start = bytes.findIndex((b) => b !== 0)
  return start < 0 ? new Uint8Array(1) : bytes.slice(start)
}

function rsa(name: 'RSASSA-PKCS1-v1_5' | 'RSA-PSS' | 'RSA-OAEP', allowed: AsymmetricUsages, ops: Partial<Algorithm>): Algorithm {
  const all = [...allowed.public, ...allowed.private]
  const use = name === 'RSA-OAEP' ? 'enc' : 'sig'
  const algs = RSA_JWK_ALG[name]!
  return {
    async generate(alg, extractable, usages) {
      only(usages, all)
      const modulusLength = alg.modulusLength as number
      const publicExponent = alg.publicExponent as Bytes
      if (!validExponent(publicExponent, modulusLength)) throw dom('OperationError', 'The RSA key generation parameters are not valid.')
      const keys = await native<Pair>('generate', { alg: name, modulusLength, publicExponent })
      return pair({ name, modulusLength, publicExponent, hash: { name: hashName(alg) } }, keys, extractable, usages, allowed)
    },
    async import(format, data, alg, extractable, usages) {
      const hash = hashName(alg)
      const request: Record<string, unknown> = { alg: name, format }
      if (format === 'spki') {
        only(usages, allowed.public)
        request.keyData = data
      } else if (format === 'pkcs8') {
        only(usages, allowed.private)
        request.keyData = data
      } else if (format === 'jwk') {
        const jwk = data as Jwk
        only(usages, jwk.d !== undefined ? allowed.private : allowed.public)
        checkKty(jwk, 'RSA')
        checkUse(jwk, use, usages)
        checkOps(jwk, usages, extractable)
        if (jwk.alg !== undefined) {
          const named = Object.keys(algs).find((h) => algs[h] === jwk.alg)
          if (named === undefined) throw dom('DataError', `The JWK alg member ${jwk.alg} is not valid for ${name}.`)
          if (named !== hash) throw dom('DataError', `The JWK alg member does not match the hash ${hash}.`)
        }
        request.n = member(jwk, 'n')
        request.e = member(jwk, 'e')
        if (jwk.d !== undefined) {
          if (jwk.oth !== undefined) throw dom('DataError', 'RSA keys with more than two primes are not supported.')
          for (const part of ['d', 'p', 'q', 'dp', 'dq', 'qi'] as const) request[part] = member(jwk, part)
        }
      } else throw dom('NotSupportedError', `${name} keys cannot be imported in the ${format} format.`)
      const imported = await native<Imported>('import', request)
      const algorithm = { name, modulusLength: imported.modulusLength!, publicExponent: minimal(imported.publicExponent!), hash: { name: hash } }
      return makeKey(imported.type, extractable, algorithm, normalizeUsages(usages), imported.key)
    },
    export(format, key) {
      const hash = hashName(stateOf(key).algorithm)
      return asymmetricExport(name, key, format, (fields) => {
        const jwk: Jwk = { kty: 'RSA', alg: algs[hash], n: encode(fields.n!), e: encode(fields.e!) }
        if (fields.d) for (const part of ['d', 'p', 'q', 'dp', 'dq', 'qi'] as const) jwk[part] = encode(fields[part]!)
        return jwk
      }, {}, false)
    },
    ...ops,
  }
}

function rsaSigner(name: 'RSASSA-PKCS1-v1_5' | 'RSA-PSS', fields: (alg: Normalized) => Record<string, unknown>): Partial<Algorithm> {
  return {
    async sign(alg, key, data) {
      requireType(key, 'private')
      return native('sign', { alg: name, hash: hashName(stateOf(key).algorithm), key: material(key), data, ...fields(alg) })
    },
    async verify(alg, key, signature, data) {
      requireType(key, 'public')
      return native('verify', { alg: name, hash: hashName(stateOf(key).algorithm), key: material(key), data, signature, ...fields(alg) })
    },
  }
}

const SIGNING = { public: ['verify'], private: ['sign'] } as const satisfies AsymmetricUsages

const ALGORITHMS: Record<string, Algorithm> = {
  'AES-CTR': aes('AES-CTR', 'CTR', CIPHER, { encrypt: cipher('encrypt', ctr), decrypt: cipher('decrypt', ctr) }),
  'AES-CBC': aes('AES-CBC', 'CBC', CIPHER, { encrypt: cipher('encrypt', cbc), decrypt: cipher('decrypt', cbc) }),
  'AES-GCM': aes('AES-GCM', 'GCM', CIPHER, { encrypt: cipher('encrypt', gcm), decrypt: cipher('decrypt', gcm) }),
  'AES-KW': aes('AES-KW', 'KW', ['wrapKey', 'unwrapKey'], { wrap: cipher('encrypt', () => ({})), unwrap: cipher('decrypt', () => ({})) }),
  HMAC: hmac,
  HKDF: kdf('HKDF', (alg) => ({ salt: alg.salt, info: alg.info })),
  PBKDF2: kdf('PBKDF2', (alg) => ({ salt: alg.salt, iterations: alg.iterations })),
  ECDSA: ecdsa,
  ECDH: ecdh,
  Ed25519: ed25519,
  X25519: x25519,
  'RSASSA-PKCS1-v1_5': rsa('RSASSA-PKCS1-v1_5', SIGNING, rsaSigner('RSASSA-PKCS1-v1_5', () => ({}))),
  'RSA-PSS': rsa('RSA-PSS', SIGNING, rsaSigner('RSA-PSS', (alg) => ({ saltLength: alg.saltLength }))),
  'RSA-OAEP': rsa('RSA-OAEP', { public: ['encrypt', 'wrapKey'], private: ['decrypt', 'unwrapKey'] }, {
    async encrypt(alg, key, data) {
      requireType(key, 'public')
      return native('encrypt', { alg: 'RSA-OAEP', hash: hashName(stateOf(key).algorithm), key: material(key), data, label: alg.label })
    },
    async decrypt(alg, key, data) {
      requireType(key, 'private')
      return native('decrypt', { alg: 'RSA-OAEP', hash: hashName(stateOf(key).algorithm), key: material(key), data, label: alg.label })
    },
  }),
}

export function algorithm(name: string): Algorithm {
  return ALGORITHMS[name]!
}
