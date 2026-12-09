import { createCipheriv, createDecipheriv, createHash, createHmac, randomFillSync, randomUUID, timingSafeEqual } from 'node:crypto'
import { deserialize, serialize } from 'node:v8'
import zlib from 'node:zlib'
import vm from 'node:vm'
import type { CompressionNative, CryptoNative, HostNative } from '../../src/native.ts'

const HOST_OBJECT = '\u0000acde-host-object'

export class MockHost implements HostNative {
  readonly start = performance.now()
  readonly errors: unknown[] = []
  readonly logs: [number, string][] = []
  readonly assets = new Map<string, string | Uint8Array>()
  frameRequests = 0
  context: vm.Context | null = null
  readonly compression: CompressionNative = mockCompression(() => this.context)
  readonly crypto: CryptoNative = mockCrypto(() => this.context)
  afterTask: () => void = () => {}
  #timers = new Map<number, NodeJS.Timeout>()
  #next = 1

  now(): number {
    return performance.now() - this.start
  }
  timeOrigin(): number {
    return performance.timeOrigin + this.start
  }
  setTimer(ms: number, callback: () => void, refed = true): number {
    const handle = this.#next++
    const timer = setTimeout(() => {
      this.#timers.delete(handle)
      try {
        callback()
      } catch (error) {
        this.reportError(error)
      }
      setImmediate(() => this.afterTask())
    }, ms)
    if (!refed) timer.unref()
    this.#timers.set(handle, timer)
    return handle
  }
  clearTimer(handle: number): void {
    const timer = this.#timers.get(handle)
    if (timer) clearTimeout(timer)
    this.#timers.delete(handle)
  }
  refTimer(handle: number, refed: boolean): void {
    const timer = this.#timers.get(handle)
    if (refed) timer?.ref()
    else timer?.unref()
  }
  dispose(): void {
    for (const timer of this.#timers.values()) clearTimeout(timer)
    this.#timers.clear()
  }
  queueMicrotask(callback: () => void): void {
    queueMicrotask(callback)
  }
  gc(): void {
    ;(globalThis as { gc?: () => void }).gc?.()
  }
  requestFrame(): void {
    this.frameRequests++
  }
  reportError(error: unknown): void {
    this.errors.push(error)
  }
  print(level: number, text: string): void {
    this.logs.push([level, text])
  }
  log(): void {}
  logEnabled(): boolean {
    return false
  }
  clock(): number {
    return performance.now()
  }
  importModule(url: string): Promise<unknown> {
    return Promise.reject(new Error(`modules are not supported in tests: ${url}`))
  }
  defineModule(url: string): void {
    throw new Error(`modules are not supported in tests: ${url}`)
  }
  moduleSource: ((url: string) => string | null) | null = null
  moduleBytes: ((url: string) => Uint8Array | null) | null = null
  readonly aliases: [string, string][] = []

  addUrlAlias(from: string, to: string): void {
    this.aliases.push([from, to])
  }

  urlAliases(): [string, string][] {
    return [...this.aliases]
  }

  readonly schemes: [string, boolean][] = []

  addAppScheme(name: string, standard: boolean): void {
    const key = name.toLowerCase()
    if (['http', 'https', 'file', 'data', 'blob', 'acde', 'javascript', 'about', 'ws', 'wss'].includes(key)) throw new TypeError(`${key}: URLs are the web's or the runtime's, not the app's own`)
    const known = this.schemes.find(([n]) => n === key)
    if (known) known[1] ||= standard
    else this.schemes.push([key, standard])
  }

  appSchemes(): [string, boolean][] {
    return this.schemes.map(([n, s]) => [n, s])
  }

  urlAlias(url: string): string | undefined {
    const found = this.aliases.filter(([from]) => url.startsWith(from)).sort((a, b) => b[0].length - a[0].length)[0]
    return found ? `${found[1]}${url.slice(found[0].length)}` : undefined
  }

  setModuleSource(source: ((url: string) => string | null) | null): void {
    this.moduleSource = source
  }

  setModuleBytes(bytes: ((url: string) => Uint8Array | null) | null): void {
    this.moduleBytes = bytes
  }

  refuseModule(url: string): void {
    throw new Error(`modules are not supported in tests: ${url}`)
  }
  async runModule(source: string, url: string): Promise<unknown> {
    return vm.runInContext(`(async () => {\n${source}\n})()`, this.context!, { filename: url })
  }
  runScript(source: string, url: string): unknown {
    return vm.runInContext(source, this.context!, { filename: url })
  }
  sealedRuns: string[] = []
  runSealed(handle: number, url: string): void {
    this.sealedRuns.push(url)
    const bytes = vm.runInContext(`globalThis.__sealed?.take(${handle}) ?? null`, this.context!) as Uint8Array | null
    if (!bytes) throw new TypeError('runSealed: no script of another origin is held under that handle')
    vm.runInContext(new TextDecoder().decode(bytes), this.context!, { filename: url })
  }
  readAsset(url: string): Uint8Array | null {
    const asset = this.assets.get(new URL(url).pathname)
    if (asset === undefined) return null
    return typeof asset === 'string' ? new TextEncoder().encode(asset) : asset
  }
  encodeUtf8(text: string): Uint8Array {
    return new TextEncoder().encode(text)
  }
  decode(bytes: Uint8Array, label: string, fatal: boolean, ignoreBom: boolean): string {
    return new TextDecoder(label, { fatal, ignoreBOM: ignoreBom }).decode(bytes)
  }
  readonly decoders = new Map<number, TextDecoder>()
  encodingName(label: string): string | null {
    if (label.trim() === '') return null
    try {
      return new TextDecoder(label).encoding
    } catch {
      return null
    }
  }
  openDecoder(encoding: string, fatal: boolean, ignoreBom: boolean): number {
    const id = this.#next++
    this.decoders.set(id, new TextDecoder(encoding, { fatal, ignoreBOM: ignoreBom }))
    return id
  }
  decodeChunk(id: number, bytes: Uint8Array, last: boolean): string {
    const decoder = this.decoders.get(id)
    if (!decoder) throw new TypeError('decodeChunk: no such decoder')
    try {
      return decoder.decode(bytes, { stream: !last })
    } catch (error) {
      this.decoders.delete(id)
      throw error
    } finally {
      if (last) this.decoders.delete(id)
    }
  }
  closeDecoder(id: number): void {
    this.decoders.delete(id)
  }
  parseUrl(input: string, base: string | null) {
    try {
      const u = base === null ? new URL(input) : new URL(input, base)
      const own = u.protocol === 'blob:' ? URL.parse(u.pathname) : u
      const scheme = own?.protocol.slice(0, -1)
      const standard = own && this.schemes?.some(([n, s]) => n === scheme && s) && own.host
      return { href: u.href, origin: standard ? `${scheme}://${own.host}` : u.origin, protocol: u.protocol, username: u.username, password: u.password, host: u.host, hostname: u.hostname, port: u.port, pathname: u.pathname, search: u.search, hash: u.hash }
    } catch {
      return null
    }
  }
  #hooks: { brand: symbol; revive: (root: unknown, placeholders: readonly [object, unknown][]) => unknown; write: (object: object) => unknown } | null = null
  cloneHooks(brand: symbol, revive: (root: unknown, placeholders: readonly [object, unknown][]) => unknown, write: (object: object) => unknown): void {
    this.#hooks = { brand, revive, write }
  }
  serialize(value: unknown): Uint8Array {
    const hooks = this.#hooks
    if (!hooks) return serialize(value)
    const copies = new Map<object, unknown>()
    const copy = (item: unknown): unknown => {
      if (item === null || typeof item !== 'object') return item
      if (copies.has(item)) return copies.get(item)
      if (typeof (item as Record<symbol, unknown>)[hooks.brand] === 'function') {
        const marker = { [HOST_OBJECT]: null as unknown }
        copies.set(item, marker)
        marker[HOST_OBJECT] = copy(hooks.write(item))
        return marker
      }
      if (Array.isArray(item)) {
        const out: unknown[] = []
        copies.set(item, out)
        for (const entry of item) out.push(copy(entry))
        return out
      }
      if (item instanceof Map) {
        const out = new Map()
        copies.set(item, out)
        for (const [k, v] of item) out.set(copy(k), copy(v))
        return out
      }
      if (item instanceof Set) {
        const out = new Set()
        copies.set(item, out)
        for (const v of item) out.add(copy(v))
        return out
      }
      const proto = Object.getPrototypeOf(item)
      if (proto !== null && Object.getPrototypeOf(proto) !== null) return item
      const out: Record<string, unknown> = {}
      copies.set(item, out)
      for (const [k, v] of Object.entries(item)) out[k] = copy(v)
      return out
    }
    return serialize(copy(value))
  }
  deserialize(bytes: Uint8Array): unknown {
    const root = deserialize(bytes)
    const hooks = this.#hooks
    if (!hooks) return root
    const pairs: [object, unknown][] = []
    const swapped = new Map<object, object>()
    const seen = new Set<object>()
    const swap = (item: unknown): unknown => {
      if (item === null || typeof item !== 'object') return item
      if (Object.prototype.hasOwnProperty.call(item, HOST_OBJECT)) {
        let placeholder = swapped.get(item)
        if (!placeholder) {
          placeholder = {}
          swapped.set(item, placeholder)
          pairs.push([placeholder, swap((item as Record<string, unknown>)[HOST_OBJECT])])
        }
        return placeholder
      }
      if (seen.has(item)) return item
      seen.add(item)
      if (item instanceof Map) {
        const entries = [...item].map(([k, v]) => [swap(k), swap(v)] as const)
        item.clear()
        for (const [k, v] of entries) item.set(k, v)
      } else if (item instanceof Set) {
        const values = [...item].map(swap)
        item.clear()
        for (const v of values) item.add(v)
      } else if (Array.isArray(item) || Object.getPrototypeOf(Object.getPrototypeOf(item) ?? Object.prototype) === null) {
        for (const [k, v] of Object.entries(item)) (item as Record<string, unknown>)[k] = swap(v)
      }
      return item
    }
    const value = swap(root)
    return pairs.length === 0 ? value : hooks.revive(value, pairs)
  }
  randomBytes(buffer: Uint8Array): void {
    randomFillSync(buffer)
  }
  randomUUID(): string {
    return randomUUID()
  }
}

const CODERS: Record<string, [(b: Uint8Array) => Uint8Array, (b: Uint8Array) => Uint8Array]> = {
  deflate: [zlib.deflateSync, zlib.inflateSync],
  'deflate-raw': [zlib.deflateRawSync, zlib.inflateRawSync],
  gzip: [zlib.gzipSync, zlib.gunzipSync],
}

function mockCompression(context: () => vm.Context | null): CompressionNative {
  const open = new Map<number, { code: (b: Uint8Array) => Uint8Array; parts: Uint8Array[] }>()
  let next = 0
  const bytes = (n: number) => (context() ? (vm.runInContext('(n) => new Uint8Array(n)', context()!) as (n: number) => Uint8Array)(n) : new Uint8Array(n))
  return {
    open(format, compress) {
      open.set(++next, { code: CODERS[format]![compress ? 0 : 1], parts: [] })
      return next
    },
    push(id, chunk) {
      const view = ArrayBuffer.isView(chunk) ? new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength) : new Uint8Array(chunk)
      open.get(id)!.parts.push(view.slice())
      return bytes(0)
    },
    finish(id) {
      const coder = open.get(id)!
      open.delete(id)
      let result: Uint8Array
      try {
        result = coder.code(Buffer.concat(coder.parts))
      } catch (e) {
        throw new TypeError(`The compressed data is invalid: ${e}`)
      }
      const out = bytes(result.length)
      out.set(result)
      return out
    },
    close(id) {
      open.delete(id)
    },
  }
}

const HASHES: Record<string, string> = { 'SHA-1': 'sha1', 'SHA-256': 'sha256', 'SHA-384': 'sha384', 'SHA-512': 'sha512' }
const HMAC_JWK: Record<string, string> = { 'SHA-1': 'HS1', 'SHA-256': 'HS256', 'SHA-384': 'HS384', 'SHA-512': 'HS512' }
const KEY_USAGES = ['encrypt', 'decrypt', 'sign', 'verify', 'deriveKey', 'deriveBits', 'wrapKey', 'unwrapKey']

class MockCryptoError extends Error {
  constructor(message: string, readonly code: string) {
    super(message)
  }
}

function mockCrypto(context: () => vm.Context | null): CryptoNative {
  const buffer = (data: Uint8Array): ArrayBuffer => {
    const make = context() ? vm.runInContext('(n) => new ArrayBuffer(n)', context()!) as (n: number) => ArrayBuffer : (n: number) => new ArrayBuffer(n)
    const out = make(data.length)
    new Uint8Array(out).set(data)
    return out
  }
  const later = <T>(work: () => T): Promise<T> => new Promise((resolve, reject) => setTimeout(() => {
    try {
      resolve(work())
    } catch (error) {
      reject(error)
    }
  }, 0))
  const aesGcm = (key: Uint8Array, request: Record<string, unknown>, encrypt: boolean): Uint8Array => {
    const iv = request.iv as Uint8Array
    const tag = (request.tagLength as number) / 8
    const data = request.data as Uint8Array
    const name = `aes-${key.length * 8}-gcm` as 'aes-128-gcm'
    if (encrypt) {
      const cipher = createCipheriv(name, key, iv, { authTagLength: tag })
      if (request.additionalData) cipher.setAAD(request.additionalData as Uint8Array)
      return Buffer.concat([cipher.update(data), cipher.final(), cipher.getAuthTag()])
    }
    if (data.length < tag) throw new MockCryptoError('The AES-GCM ciphertext is shorter than the tag', 'OperationError')
    const decipher = createDecipheriv(name, key, iv, { authTagLength: tag })
    if (request.additionalData) decipher.setAAD(request.additionalData as Uint8Array)
    decipher.setAuthTag(data.subarray(data.length - tag))
    try {
      return Buffer.concat([decipher.update(data.subarray(0, data.length - tag)), decipher.final()])
    } catch {
      throw new MockCryptoError('The AES-GCM tag does not match', 'OperationError')
    }
  }
  const sealedKeys = new Map<string, { material: Uint8Array; meta: string }>()
  const ordered = (usages: readonly string[]) => KEY_USAGES.filter((usage) => usages.includes(usage))
  const metaOf = (type: string, extractable: boolean, alg: string, usages: readonly string[], hash: unknown) =>
    JSON.stringify([type, extractable, alg, ordered(usages), hash ?? null])
  const seal = (type: string, extractable: boolean, alg: string, usages: readonly string[], material: Uint8Array, extra: Record<string, unknown>, hash?: unknown) => {
    if (type !== 'public' && ordered(usages).length === 0) throw new MockCryptoError('Usages cannot be empty when creating a key', 'SyntaxError')
    const sealed = randomFillSync(new Uint8Array(16))
    sealedKeys.set(Buffer.from(sealed).toString('hex'), { material: material.slice(), meta: metaOf(type, extractable, alg, usages, hash) })
    return { type, extractable, usages: ordered(usages), sealed, ...extra }
  }
  const open = (request: Record<string, unknown>, usage: string | null) => {
    const handle = request.key as { sealed: Uint8Array; type: string; extractable: boolean; alg: string; usages: string[]; hash?: string }
    const entry = sealedKeys.get(Buffer.from(handle.sealed).toString('hex'))
    if (!entry || entry.meta !== metaOf(handle.type, handle.extractable, handle.alg, handle.usages, handle.hash)) throw new MockCryptoError('The key was not sealed here', 'DataError')
    if (usage !== null && (handle.alg !== request.alg || !handle.usages.includes(usage))) throw new MockCryptoError(`The key cannot ${usage}`, 'InvalidAccessError')
    return { ...handle, material: entry.material }
  }
  const secretBits = (bits: number) => {
    const out = randomFillSync(new Uint8Array(Math.ceil(bits / 8)))
    if (bits % 8) out[out.length - 1]! &= 0xff << (8 - (bits % 8))
    return out
  }
  const jwkAlg = (alg: string, bits: number, hash: unknown) => (alg === 'HMAC' ? HMAC_JWK[hash as string]! : `A${bits}${alg.slice(4)}`)
  const secret = (alg: string) => alg === 'HMAC' || alg === 'HKDF' || alg === 'PBKDF2' || alg.startsWith('AES-')
  return {
    digest(algorithm, data) {
      const name = HASHES[algorithm]
      if (!name) throw new TypeError(`digest: unknown algorithm ${algorithm}`)
      const bytes = data.slice()
      return later(() => buffer(createHash(name).update(bytes).digest()))
    },
    run(op, request) {
      return later(() => {
        const alg = (request.alg ?? (request.key as { alg?: string } | undefined)?.alg) as string
        const extractable = request.extractable as boolean
        const usages = request.usages as string[]
        const mac = (key: { material: Uint8Array; hash?: string }) => createHmac(HASHES[key.hash!]!, key.material).update(request.data as Uint8Array).digest()
        const bound = alg === 'HMAC' ? request.hash : undefined
        if (op === 'generate' && (alg === 'HMAC' || alg.startsWith('AES-'))) {
          const bits = request.length as number
          return seal('secret', extractable, alg, usages, secretBits(bits), { length: bits }, bound)
        }
        if (op === 'import' && secret(alg)) {
          const keyData = request.keyData as Uint8Array
          const bytes = request.format === 'jwk' ? new Uint8Array(Buffer.from(JSON.parse(Buffer.from(keyData).toString('utf8')).k, 'base64url')) : keyData
          const bits = alg === 'HMAC' ? ((request.length as number | undefined) ?? bytes.length * 8) : bytes.length * 8
          const extra = alg === 'HKDF' || alg === 'PBKDF2' ? {} : { length: bits }
          return seal('secret', extractable, alg, usages, bytes.slice(0, Math.ceil(bits / 8)), extra, bound)
        }
        if (op === 'export' && secret(alg)) {
          const key = open(request, null)
          if (!key.extractable) throw new MockCryptoError('The key is not extractable', 'InvalidAccessError')
          if (request.format === 'raw') return buffer(key.material)
          const k = Buffer.from(key.material).toString('base64url')
          return { alg: jwkAlg(alg, key.material.length * 8, key.hash), ext: key.extractable, k, key_ops: ordered(key.usages), kty: 'oct' }
        }
        if (op === 'sign' && alg === 'HMAC') return buffer(mac(open(request, 'sign')))
        if (op === 'verify' && alg === 'HMAC') {
          const signature = request.signature as Uint8Array
          const expected = mac(open(request, 'verify'))
          return signature.length === expected.length && timingSafeEqual(expected, signature)
        }
        if ((op === 'encrypt' || op === 'decrypt') && alg === 'AES-GCM') return buffer(aesGcm(open(request, op).material, request, op === 'encrypt'))
        throw new MockCryptoError(`The mock host does not run ${op} for ${alg}`, 'NotSupportedError')
      })
    },
  }
}
