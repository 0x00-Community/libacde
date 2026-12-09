import { Level, Log } from './log'
import { callOn } from './primordials'

type RpcMessage =
  | { rpc: 'call'; id: number; service: string; method: string; args: unknown[]; refs?: true }
  | { rpc: 'result'; id: number; value?: unknown; error?: RemoteError; refs?: true }
  | { rpc: 'invoke'; fn: number; args: unknown[]; refs?: true }
  | { rpc: 'release'; fn: number }
  | { rpc: 'violation'; code: string; text: string }

interface RemoteError {
  readonly name: string
  readonly message: string
  readonly fields: Record<string, unknown>
}

const FN = '__acdeFn'
const PERF = 'perf::rpc'

const { apply, defineProperty, getOwnPropertyDescriptor, getPrototypeOf } = Reflect
const { isArray } = Array
const { hasOwn, is, keys } = Object
const OBJECT = Object.prototype
const ERROR = Error.prototype
const NewError = Error
const NewPromise = Promise
const text = String
const { get: mapGet, set: mapSet, delete: mapDelete, clear: mapClear, forEach: mapForEach } = Map.prototype
const { register } = FinalizationRegistry.prototype

function own(object: object, key: PropertyKey): unknown {
  const found = getOwnPropertyDescriptor(object, key)
  return found !== undefined && hasOwn(found, 'value') ? found.value : undefined
}

function data(object: object, key: PropertyKey): unknown {
  for (let at: object | null = object; at !== null; at = getPrototypeOf(at) as object | null) {
    const found = getOwnPropertyDescriptor(at, key)
    if (found !== undefined) return hasOwn(found, 'value') ? found.value : undefined
  }
  return undefined
}

function put(object: object, key: PropertyKey, value: unknown): void {
  defineProperty(object, key, { __proto__: null, value, writable: true, enumerable: true, configurable: true } as PropertyDescriptor)
}

function isError(value: unknown): value is Error {
  if (typeof value !== 'object' || value === null) return false
  for (let at = getPrototypeOf(value) as object | null; at !== null; at = getPrototypeOf(at) as object | null) if (at === ERROR) return true
  return false
}

type RpcServer = (service: string, method: string, args: unknown[]) => unknown

interface Pending {
  readonly resolve: (value: unknown) => void
  readonly reject: (error: Error) => void
  readonly timed: [string, number] | undefined
}

export class Rpc {
  readonly #post: (message: RpcMessage) => void
  #next = 1
  readonly #pending = new Map<number, Pending>()
  readonly #functions = new Map<number, (...args: unknown[]) => unknown>()
  readonly #held = new FinalizationRegistry<number>((fn) => this.#post({ rpc: 'release', fn }))
  #server: RpcServer | null = null

  constructor(post: (message: unknown) => void) {
    this.#post = post
  }

  receive(message: unknown): boolean {
    if (typeof message !== 'object' || message === null || !hasOwn(message, 'rpc')) return false
    void this.#receive(message)
    return true
  }

  static calls<const N extends string>(rpc: () => Rpc, service: string, ...names: N[]): Record<N, (...args: unknown[]) => Promise<unknown>> {
    return Object.fromEntries(names.map((name) => [name, (...args: unknown[]) => rpc().call(service, name, args)])) as Record<N, (...args: unknown[]) => Promise<unknown>>
  }

  serve(server: RpcServer): void {
    this.#server = server
  }

  call(service: string, method: string, args: readonly unknown[] = []): Promise<unknown> {
    const id = this.#next++
    const timed: [string, number] | undefined = Log.enabled(PERF) ? [`${service}.${method}`, Log.clock()] : undefined
    return new NewPromise((resolve, reject) => {
      callOn(this.#pending, mapSet, id, { resolve, reject, timed })
      const out = this.#out(args) as unknown[]
      this.#post({ rpc: 'call', id, service, method, args: out, ...(out !== args ? { refs: true as const } : {}) })
    })
  }

  fail(reason: string): void {
    callOn(this.#pending, mapForEach, (waiting: Pending) => waiting.reject(new NewError(reason)))
    callOn(this.#pending, mapClear)
    callOn(this.#functions, mapClear)
  }

  async #receive(message: object): Promise<void> {
    const kind = own(message, 'rpc')
    if (kind === 'release') {
      callOn(this.#functions, mapDelete, own(message, 'fn') as number)
      return
    }
    if (kind === 'violation') {
      console.error(own(message, 'text'))
      return
    }
    const refs = !!own(message, 'refs')
    const incoming = <T>(value: T): T => (refs ? (this.#in(value) as T) : value)
    if (kind === 'result') {
      const id = own(message, 'id') as number
      const waiting = callOn(this.#pending, mapGet, id) as Pending | undefined
      if (!waiting) return
      callOn(this.#pending, mapDelete, id)
      const error = own(message, 'error')
      if (waiting.timed) Log.write(Level.Debug, PERF, `call ${waiting.timed[0]} error=${!!error} ms=${(Log.clock() - waiting.timed[1]).toFixed(3)}`)
      if (error) waiting.reject(Rpc.#error(error))
      else waiting.resolve(incoming(own(message, 'value')))
      return
    }
    if (kind === 'invoke') {
      const fn = callOn(this.#functions, mapGet, own(message, 'fn') as number) as ((...args: unknown[]) => unknown) | undefined
      const args = incoming(own(message, 'args'))
      try {
        if (fn) await apply(fn, undefined, isArray(args) ? args : [])
      } catch (error) {
        Log.write(Level.Warn, 'acde_host', `callback failed: ${text(data(error as object, 'message'))}`)
      }
      return
    }
    const id = own(message, 'id')
    const service = text(own(message, 'service'))
    const method = text(own(message, 'method'))
    const started = Log.enabled(PERF) ? Log.clock() : -1
    try {
      if (!this.#server) throw new NewError('acde: nothing serves calls here')
      const args = incoming(own(message, 'args'))
      const value = await this.#server(service, method, isArray(args) ? args : [])
      if (started >= 0) Log.write(Level.Debug, PERF, `serve ${service}.${method} ms=${(Log.clock() - started).toFixed(3)}`)
      const out = this.#out(value)
      this.#post({ rpc: 'result', id, value: out, ...(out !== value ? { refs: true as const } : {}) } as RpcMessage)
    } catch (error) {
      this.#post({ rpc: 'result', id, error: Rpc.#remote(error) } as RpcMessage)
    }
  }

  #out(value: unknown): unknown {
    if (typeof value === 'function') {
      const fn = this.#next++
      callOn(this.#functions, mapSet, fn, value as (...args: unknown[]) => unknown)
      return { [FN]: fn }
    }
    return Rpc.#map(value, (item) => this.#out(item))
  }

  #in(value: unknown): unknown {
    const fn = Rpc.#plain(value) ? own(value, FN) : undefined
    if (typeof fn === 'number') {
      const call = (...args: unknown[]) => {
        const out = this.#out(args) as unknown[]
        this.#post({ rpc: 'invoke', fn, args: out, ...(out !== args ? { refs: true as const } : {}) })
      }
      callOn(this.#held, register, call, fn)
      return call
    }
    return Rpc.#map(value, (item) => this.#in(item))
  }

  static #map(value: unknown, convert: (item: unknown) => unknown): unknown {
    if (isArray(value)) {
      const length = value.length
      let copy: unknown[] | null = null
      for (let i = 0; i < length; i++) {
        const item = own(value, i)
        const converted = convert(item)
        if (!copy && is(converted, item)) continue
        if (!copy) {
          copy = []
          for (let j = 0; j < i; j++) put(copy, j, own(value, j))
        }
        put(copy, i, converted)
      }
      return copy ?? value
    }
    if (!Rpc.#plain(value)) return value
    const names = keys(value)
    let copy: Record<string, unknown> | null = null
    for (let i = 0; i < names.length; i++) {
      const key = names[i]!
      const item = own(value, key)
      const converted = convert(item)
      if (!copy && is(converted, item)) continue
      copy ??= { ...value }
      put(copy, key, converted)
    }
    return copy ?? value
  }

  static #plain(value: unknown): value is Record<string, unknown> {
    if (typeof value !== 'object' || value === null) return false
    const proto = getPrototypeOf(value)
    return proto === OBJECT || proto === null
  }

  static #remote(error: unknown): RemoteError {
    if (!isError(error)) return { name: 'Error', message: text(error), fields: {} }
    const fields: Record<string, unknown> = {}
    const names = keys(error)
    for (let i = 0; i < names.length; i++) {
      const key = names[i]!
      const value = own(error, key)
      if (value === null || typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean') put(fields, key, value)
    }
    return { name: text(data(error, 'name')), message: text(data(error, 'message')), fields }
  }

  static #error(remote: unknown): Error {
    const given = typeof remote === 'object' && remote !== null ? remote : {}
    const error = new NewError(text(own(given, 'message') ?? ''))
    put(error, 'name', text(own(given, 'name') ?? 'Error'))
    const fields = own(given, 'fields')
    if (typeof fields === 'object' && fields !== null) {
      const names = keys(fields)
      for (let i = 0; i < names.length; i++) put(error, names[i]!, own(fields, names[i]!))
    }
    return error
  }
}
