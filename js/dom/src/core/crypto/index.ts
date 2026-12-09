import { DOMException, QuotaExceededError } from '../exception'
import { host, illegal, KEY, tag } from '../host'
import { type Algorithm, algorithm as algorithmOf, type CryptoKeyPair } from './algorithms'
import { arrayBufferView, type Bytes, bufferSource, copy, dom, Failure, identifier, isBufferSource, type KeyFormat, keyFormat, type KeyUsage, keyUsages, enforceRange, typedArrayName } from './idl'
import { type Jwk, jwkBytes, parseJwk, toJwk, toObject } from './jwk'
import { CryptoKey, isCryptoKey, normalizeUsages, stateOf } from './key'
import { normalize, type Normalized, type Op } from './normalize'

export { CryptoKey } from './key'

type AlgorithmIdentifier = string | { name: string }
type BufferSource = ArrayBuffer | ArrayBufferView

function cryptoKey(value: unknown, failure: Failure, position: number): CryptoKey {
  if (!isCryptoKey(value)) throw failure.type(`parameter ${position} is not of type 'CryptoKey'.`)
  return value
}

function checkKey(normalized: Normalized, key: CryptoKey, usage: KeyUsage): void {
  const state = stateOf(key)
  if (normalized.name !== state.algorithm.name) throw dom('InvalidAccessError', `The key is not a ${normalized.name} key.`)
  if (!state.usages.includes(usage)) throw dom('InvalidAccessError', `The key does not support the '${usage}' operation.`)
}

function finish(key: CryptoKey, extractable: boolean, usages: readonly KeyUsage[]): CryptoKey {
  const state = stateOf(key)
  if ((state.type === 'secret' || state.type === 'private') && usages.length === 0) throw dom('SyntaxError', 'Usages cannot be empty when creating a key.')
  state.extractable = extractable
  state.usages = normalizeUsages(usages)
  return key
}

function normalizeEither(first: Op, second: Op, alg: object | string, failure: Failure): Normalized {
  try {
    return normalize(first, alg, failure)
  } catch {
    return normalize(second, alg, failure)
  }
}

async function exportKey(format: KeyFormat, key: CryptoKey): Promise<Bytes | Jwk> {
  const state = stateOf(key)
  const spec = algorithmOf(state.algorithm.name)
  if (!spec.export) throw dom('NotSupportedError', `${state.algorithm.name} keys cannot be exported.`)
  if (!state.extractable) throw dom('InvalidAccessError', 'The key is not extractable.')
  return spec.export(format, key)
}

async function importKey(format: KeyFormat, data: Bytes | Jwk, normalized: Normalized, extractable: boolean, usages: readonly KeyUsage[]): Promise<CryptoKey> {
  const spec = algorithmOf(normalized.name)
  if (!spec.import) throw dom('NotSupportedError', `${normalized.name} keys cannot be imported.`)
  return finish(await spec.import(format, data, normalized, extractable, usages), extractable, usages)
}

function result(value: Bytes): ArrayBuffer {
  return new Uint8Array(value).buffer
}

export class SubtleCrypto {
  readonly #brand = true

  constructor(...key: unknown[]) {
    illegal(key[0])
  }

  static #run<T>(self: unknown, method: string, given: number, required: number, steps: (failure: Failure) => () => Promise<T>): Promise<T> {
    const failure = new Failure(method)
    try {
      if (typeof self !== 'object' || self === null || !(#brand in self)) throw new TypeError('Illegal invocation')
      if (given < required) throw failure.type(`${required} arguments required, but only ${given} present.`)
      const parallel = steps(failure)
      return (async () => {
        await undefined
        return parallel()
      })()
    } catch (error) {
      return Promise.reject(error)
    }
  }

  encrypt(algorithm: AlgorithmIdentifier, key: CryptoKey, data: BufferSource): Promise<ArrayBuffer> {
    return SubtleCrypto.#run(this, 'encrypt', arguments.length, 3, (failure) => cipher('encrypt', algorithm, key, data, failure))
  }

  decrypt(algorithm: AlgorithmIdentifier, key: CryptoKey, data: BufferSource): Promise<ArrayBuffer> {
    return SubtleCrypto.#run(this, 'decrypt', arguments.length, 3, (failure) => cipher('decrypt', algorithm, key, data, failure))
  }

  sign(algorithm: AlgorithmIdentifier, key: CryptoKey, data: BufferSource): Promise<ArrayBuffer> {
    return SubtleCrypto.#run(this, 'sign', arguments.length, 3, (failure) => {
      const alg = identifier(algorithm)
      const k = cryptoKey(key, failure, 2)
      const source = bufferSource(data, failure, 'parameter 3')
      const normalized = normalize('sign', alg, failure)
      const message = copy(source)
      return async () => {
        checkKey(normalized, k, 'sign')
        return lookup(normalized, 'sign').sign!(normalized, k, message)
      }
    })
  }

  verify(algorithm: AlgorithmIdentifier, key: CryptoKey, signature: BufferSource, data: BufferSource): Promise<boolean> {
    return SubtleCrypto.#run(this, 'verify', arguments.length, 4, (failure) => {
      const alg = identifier(algorithm)
      const k = cryptoKey(key, failure, 2)
      const signed = bufferSource(signature, failure, 'parameter 3')
      const source = bufferSource(data, failure, 'parameter 4')
      const normalized = normalize('verify', alg, failure)
      const signatureBytes = copy(signed)
      const message = copy(source)
      return async () => {
        checkKey(normalized, k, 'verify')
        return lookup(normalized, 'verify').verify!(normalized, k, signatureBytes, message)
      }
    })
  }

  digest(algorithm: AlgorithmIdentifier, data: BufferSource): Promise<ArrayBuffer> {
    return SubtleCrypto.#run(this, 'digest', arguments.length, 2, (failure) => {
      const alg = identifier(algorithm)
      const source = bufferSource(data, failure, 'parameter 2')
      const normalized = normalize('digest', alg, failure)
      const message = copy(source)
      return () => host.crypto.digest(normalized.name, message)
    })
  }

  generateKey(algorithm: AlgorithmIdentifier, extractable: boolean, keyUsages_: Iterable<KeyUsage>): Promise<CryptoKey | CryptoKeyPair> {
    return SubtleCrypto.#run(this, 'generateKey', arguments.length, 3, (failure) => {
      const alg = identifier(algorithm)
      const ext = Boolean(extractable)
      const usages = keyUsages(keyUsages_, failure)
      const normalized = normalize('generateKey', alg, failure)
      return async () => {
        const generated = await algorithmOf(normalized.name).generate!(normalized, ext, usages)
        if (isCryptoKey(generated)) {
          const type = stateOf(generated).type
          if ((type === 'secret' || type === 'private') && usages.length === 0) throw dom('SyntaxError', 'Usages cannot be empty when creating a key.')
          return generated
        }
        if (stateOf(generated.privateKey).usages.length === 0) throw dom('SyntaxError', 'Usages cannot be empty when creating a key.')
        return { privateKey: generated.privateKey, publicKey: generated.publicKey }
      }
    })
  }

  deriveKey(algorithm: AlgorithmIdentifier, baseKey: CryptoKey, derivedKeyType: AlgorithmIdentifier, extractable: boolean, keyUsages_: Iterable<KeyUsage>): Promise<CryptoKey> {
    return SubtleCrypto.#run(this, 'deriveKey', arguments.length, 5, (failure) => {
      const alg = identifier(algorithm)
      const base = cryptoKey(baseKey, failure, 2)
      const derived = identifier(derivedKeyType)
      const ext = Boolean(extractable)
      const usages = keyUsages(keyUsages_, failure)
      const normalized = normalize('deriveBits', alg, failure)
      const importAlgorithm = normalize('importKey', derived, failure)
      const lengthAlgorithm = normalize('get key length', derived, failure)
      return async () => {
        checkKey(normalized, base, 'deriveKey')
        const length = algorithmOf(lengthAlgorithm.name).length!(lengthAlgorithm)
        const secret = await lookup(normalized, 'deriveBits').deriveBits!(normalized, base, length)
        return importKey('raw', new Uint8Array(secret), importAlgorithm, ext, usages)
      }
    })
  }

  deriveBits(algorithm: AlgorithmIdentifier, baseKey: CryptoKey, ...rest: [length?: number | null]): Promise<ArrayBuffer> {
    const length = rest[0]
    return SubtleCrypto.#run(this, 'deriveBits', arguments.length, 2, (failure) => {
      const alg = identifier(algorithm)
      const base = cryptoKey(baseKey, failure, 2)
      const bits = length === undefined || length === null ? null : enforceRange(length, 0xffffffff, failure, 'parameter 3')
      const normalized = normalize('deriveBits', alg, failure)
      return async () => {
        checkKey(normalized, base, 'deriveBits')
        return lookup(normalized, 'deriveBits').deriveBits!(normalized, base, bits)
      }
    })
  }

  importKey(format: KeyFormat, keyData: BufferSource | JsonWebKey, algorithm: AlgorithmIdentifier, extractable: boolean, keyUsages_: Iterable<KeyUsage>): Promise<CryptoKey> {
    return SubtleCrypto.#run(this, 'importKey', arguments.length, 5, (failure) => {
      const f = keyFormat(format, failure)
      let given: { buffer: BufferSource } | { jwk: Jwk }
      if (isBufferSource(keyData)) given = { buffer: bufferSource(keyData, failure, 'parameter 2') }
      else if (keyData === undefined || keyData === null || typeof keyData === 'object' || typeof keyData === 'function') given = { jwk: toJwk(keyData, failure) }
      else throw failure.type("parameter 2 is not of type '(ArrayBuffer or ArrayBufferView or JsonWebKey)'.")
      const alg = identifier(algorithm)
      const ext = Boolean(extractable)
      const usages = keyUsages(keyUsages_, failure)
      const normalized = normalize('importKey', alg, failure)
      let data: Bytes | Jwk
      if (f === 'jwk') {
        if (!('jwk' in given)) throw failure.type('Key data must be an object for JWK import.')
        data = given.jwk
      } else {
        if (!('buffer' in given)) throw failure.type('Key data must be a BufferSource for non-JWK formats.')
        data = copy(given.buffer)
      }
      return () => importKey(f, data, normalized, ext, usages)
    })
  }

  exportKey(format: KeyFormat, key: CryptoKey): Promise<ArrayBuffer | JsonWebKey> {
    return SubtleCrypto.#run(this, 'exportKey', arguments.length, 2, (failure) => {
      const f = keyFormat(format, failure)
      const k = cryptoKey(key, failure, 2)
      return async () => {
        const exported = await exportKey(f, k)
        return ArrayBuffer.isView(exported) ? result(exported) : (toObject(exported) as JsonWebKey)
      }
    })
  }

  wrapKey(format: KeyFormat, key: CryptoKey, wrappingKey: CryptoKey, wrapAlgorithm: AlgorithmIdentifier): Promise<ArrayBuffer> {
    return SubtleCrypto.#run(this, 'wrapKey', arguments.length, 4, (failure) => {
      const f = keyFormat(format, failure)
      const k = cryptoKey(key, failure, 2)
      const wrapping = cryptoKey(wrappingKey, failure, 3)
      const alg = identifier(wrapAlgorithm)
      const normalized = normalizeEither('wrapKey', 'encrypt', alg, failure)
      return async () => {
        checkKey(normalized, wrapping, 'wrapKey')
        const exported = await exportKey(f, k)
        const plain = ArrayBuffer.isView(exported) ? exported : jwkBytes(exported)
        const spec = algorithmOf(normalized.name)
        if (spec.wrap) return spec.wrap(normalized, wrapping, plain)
        if (spec.encrypt) return spec.encrypt(normalized, wrapping, plain)
        throw dom('NotSupportedError', `${normalized.name} cannot wrap keys.`)
      }
    })
  }

  unwrapKey(
    format: KeyFormat,
    wrappedKey: BufferSource,
    unwrappingKey: CryptoKey,
    unwrapAlgorithm: AlgorithmIdentifier,
    unwrappedKeyAlgorithm: AlgorithmIdentifier,
    extractable: boolean,
    keyUsages_: Iterable<KeyUsage>,
  ): Promise<CryptoKey> {
    return SubtleCrypto.#run(this, 'unwrapKey', arguments.length, 7, (failure) => {
      const f = keyFormat(format, failure)
      const wrapped = bufferSource(wrappedKey, failure, 'parameter 2')
      const unwrapping = cryptoKey(unwrappingKey, failure, 3)
      const alg = identifier(unwrapAlgorithm)
      const keyAlg = identifier(unwrappedKeyAlgorithm)
      const ext = Boolean(extractable)
      const usages = keyUsages(keyUsages_, failure)
      const normalized = normalizeEither('unwrapKey', 'decrypt', alg, failure)
      const importAlgorithm = normalize('importKey', keyAlg, failure)
      const ciphertext = copy(wrapped)
      return async () => {
        checkKey(normalized, unwrapping, 'unwrapKey')
        const spec = algorithmOf(normalized.name)
        let plain: ArrayBuffer
        if (spec.unwrap) plain = await spec.unwrap(normalized, unwrapping, ciphertext)
        else if (spec.decrypt) plain = await spec.decrypt(normalized, unwrapping, ciphertext)
        else throw dom('NotSupportedError', `${normalized.name} cannot unwrap keys.`)
        const bytes = new Uint8Array(plain)
        return importKey(f, f === 'jwk' ? parseJwk(bytes, failure) : bytes, importAlgorithm, ext, usages)
      }
    })
  }
}
tag(SubtleCrypto)

function lookup(normalized: Normalized, op: 'encrypt' | 'decrypt' | 'sign' | 'verify' | 'deriveBits'): Algorithm {
  const spec = algorithmOf(normalized.name)
  if (!spec[op]) throw dom('NotSupportedError', `${normalized.name} does not support ${op}.`)
  return spec
}

function cipher(op: 'encrypt' | 'decrypt', algorithmArg: unknown, key: unknown, data: unknown, failure: Failure): () => Promise<ArrayBuffer> {
  const alg = identifier(algorithmArg)
  const k = cryptoKey(key, failure, 2)
  const source = bufferSource(data, failure, 'parameter 3')
  const normalized = normalize(op, alg, failure)
  const message = copy(source)
  return async () => {
    checkKey(normalized, k, op)
    return lookup(normalized, op)[op]!(normalized, k, message)
  }
}

const INTEGER_ARRAYS = new Set(['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array'])

export class Crypto {
  #subtle: SubtleCrypto | null = null

  constructor(...key: unknown[]) {
    illegal(key[0])
  }

  static #check(self: unknown): Crypto {
    if (typeof self !== 'object' || self === null || !(#subtle in self)) throw new TypeError('Illegal invocation')
    return self as Crypto
  }

  get subtle(): SubtleCrypto {
    const self = Crypto.#check(this)
    return (self.#subtle ??= new SubtleCrypto(KEY))
  }

  getRandomValues<T extends ArrayBufferView>(array: T): T {
    Crypto.#check(this)
    const failure = new Failure('getRandomValues', 'Crypto')
    if (arguments.length < 1) throw failure.type('1 argument required, but only 0 present.')
    arrayBufferView(array, failure, 'parameter 1')
    if (!INTEGER_ARRAYS.has(typedArrayName(array) ?? '')) {
      throw new DOMException("Failed to execute 'getRandomValues' on 'Crypto': The provided ArrayBufferView is of type that is not an integer array.", 'TypeMismatchError')
    }
    if (array.byteLength > 65536) {
      throw new QuotaExceededError(`Failed to execute 'getRandomValues' on 'Crypto': The ArrayBufferView's byte length (${array.byteLength}) exceeds the number of bytes of entropy available via this API (65536).`)
    }
    host.randomBytes(new Uint8Array(array.buffer, array.byteOffset, array.byteLength))
    return array
  }

  randomUUID(): string {
    Crypto.#check(this)
    return host.randomUUID()
  }
}
tag(Crypto)
