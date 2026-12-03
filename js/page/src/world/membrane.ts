export type MainOp = 'get' | 'set' | 'has' | 'keys' | 'descriptor' | 'define' | 'delete' | 'global' | 'proto'

export interface MainSide {
  readonly helper: (op: MainOp, key?: PropertyKey, value?: unknown) => unknown
  readonly bridge: (fn: (...args: unknown[]) => unknown) => (...args: unknown[]) => unknown
  readonly enter: <T>(run: () => T) => T
}

export type WorldMode = 'isolated' | 'shared'

type AnyFunction = (...args: unknown[]) => unknown
type Descriptors = Map<PropertyKey, PropertyDescriptor>

const TYPED = [
  'Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array',
  'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array', 'DataView',
] as const

const ERRORS = ['Error', 'TypeError', 'RangeError', 'SyntaxError', 'ReferenceError', 'EvalError', 'URIError'] as const

interface Intrinsics {
  readonly objectProto: object
  readonly arrayProto: object
  readonly Array: new () => unknown[]
  readonly Object: new () => object
  readonly Promise: PromiseConstructor
  readonly then: (this: unknown, ok: AnyFunction, fail: AnyFunction) => unknown
  readonly promiseProto: object
  readonly errorProto: object
  readonly errors: Map<string, ErrorConstructor>
  readonly dateProto: object
  readonly Date: DateConstructor
  readonly regexpProto: object
  readonly RegExp: RegExpConstructor
  readonly mapProto: object
  readonly Map: MapConstructor
  readonly setProto: object
  readonly Set: SetConstructor
  readonly ArrayBuffer: ArrayBufferConstructor
  readonly typed: Map<string, new (buffer: ArrayBuffer) => ArrayBufferView>
  readonly ports: MainPorts | null
}

interface MainPorts {
  readonly Channel: new () => object
  readonly proto: object
  readonly clone: AnyFunction
  readonly post: AnyFunction
  readonly close: AnyFunction
  readonly onmessage: (this: object, value: unknown) => void
  readonly onclose: (this: object, value: unknown) => void
}

const { apply, construct, defineProperty, get, getOwnPropertyDescriptor, getPrototypeOf, has, ownKeys, set } = Reflect
const WORLD_ERRORS: ReadonlyMap<string, ErrorConstructor> = new Map([
  ['Error', Error], ['TypeError', TypeError], ['RangeError', RangeError], ['SyntaxError', SyntaxError],
  ['ReferenceError', ReferenceError], ['EvalError', EvalError], ['URIError', URIError],
])
const isView = ArrayBuffer.isView

export class Membrane {
  readonly mode: WorldMode
  readonly global: object
  readonly window: object
  readonly #main: MainSide
  readonly #snapshot = new Map<object, Descriptors>()
  readonly #globalSnapshot: Descriptors = new Map()
  readonly #proxies = new WeakMap<object, object>()
  readonly #targets = new WeakMap<object, object>()
  readonly #bridged = new WeakMap<AnyFunction, AnyFunction>()
  readonly #bridgedBack = new WeakMap<AnyFunction, AnyFunction>()
  readonly #expandos = new WeakMap<object, Map<PropertyKey, unknown>>()
  readonly #relays = new WeakMap<object, object>()
  readonly #main_: Intrinsics

  constructor(main: MainSide, mode: WorldMode) {
    this.#main = main
    this.mode = mode
    this.global = main.helper('global') as object
    for (const key of main.helper('keys') as PropertyKey[]) {
      const descriptor = main.helper('descriptor', key) as PropertyDescriptor | undefined
      if (!descriptor) continue
      this.#globalSnapshot.set(key, descriptor)
      const value = descriptor.value as { prototype?: unknown } | undefined
      if (typeof value === 'function' && value.prototype && typeof value.prototype === 'object') this.#capture(value.prototype)
    }
    this.#capture(main.helper('proto') as object | null)
    const own = (name: string) => this.#globalSnapshot.get(name)?.value as never
    const proto = (name: string) => (own(name) as { prototype: object }).prototype
    this.#main_ = {
      objectProto: proto('Object'), arrayProto: proto('Array'), Array: own('Array'), Object: own('Object'),
      Promise: own('Promise'), then: (proto('Promise') as { then: Intrinsics['then'] }).then, promiseProto: proto('Promise'),
      errorProto: proto('Error'), errors: new Map(ERRORS.map((name) => [name, own(name)])),
      dateProto: proto('Date'), Date: own('Date'), regexpProto: proto('RegExp'), RegExp: own('RegExp'),
      mapProto: proto('Map'), Map: own('Map'), setProto: proto('Set'), Set: own('Set'), ArrayBuffer: own('ArrayBuffer'),
      typed: new Map(TYPED.map((name) => [name, own(name)])),
      ports: Membrane.#mainPorts(own('MessageChannel'), own('MessagePort'), own('structuredClone')),
    }
    this.window = this.#proxy(this.global)
  }

  static #mainPorts(Channel: unknown, Port: unknown, clone: unknown): MainPorts | null {
    if (typeof Channel !== 'function' || typeof Port !== 'function' || typeof clone !== 'function') return null
    const proto = (Port as { prototype: object }).prototype
    const find = (key: string): PropertyDescriptor | undefined => {
      for (let at: object | null = proto; at; at = getPrototypeOf(at)) {
        const found = getOwnPropertyDescriptor(at, key)
        if (found) return found
      }
      return undefined
    }
    const post = find('postMessage')?.value, close = find('close')?.value, onmessage = find('onmessage')?.set, onclose = find('onclose')?.set
    if (typeof post !== 'function' || typeof close !== 'function' || !onmessage || !onclose) return null
    return { Channel: Channel as new () => object, proto, clone: clone as AnyFunction, post, close, onmessage, onclose }
  }

  #receiver(value: unknown): unknown {
    const ports = this.#main_.ports
    if (ports && value !== null && typeof value === 'object' && this.#inherits(value, ports.proto)) return this.#proxy(value)
    return this.fromMain(value)
  }

  #portToMain(port: MessagePort, ports: MainPorts): object {
    const known = this.#relays.get(port)
    if (known) return known
    const channel = construct(ports.Channel, [])
    const near = get(channel, 'port1') as object
    const far = get(channel, 'port2') as object
    const [own] = globalThis.structuredClone([port], { transfer: [port] })
    this.#relays.set(port, far)
    this.#join(own!, near, ports)
    return far
  }

  #portFromMain(port: object, ports: MainPorts): MessagePort {
    const known = this.#relays.get(port)
    if (known) return known as MessagePort
    const list = this.toMain([]) as unknown[]
    defineProperty(list, 0, { value: port, writable: true, enumerable: true, configurable: true })
    const options = new this.#main_.Object()
    defineProperty(options, 'transfer', { value: list, writable: true, enumerable: true, configurable: true })
    const own = get(apply(ports.clone, undefined, [list, options]) as object, 0) as object
    const channel = new globalThis.MessageChannel()
    this.#relays.set(port, channel.port2)
    this.#join(channel.port1, own, ports)
    return channel.port2
  }

  #join(world: MessagePort, main: object, ports: MainPorts): void {
    world.onmessage = (event) => {
      try {
        apply(ports.post, main, [this.toMain(event.data), this.toMain([...event.ports])])
      } catch {
        console.warn('a MessagePort message could not cross from the isolated world to the page; it was dropped')
      }
    }
    world.addEventListener('close', () => apply(ports.close, main, []))
    apply(ports.onmessage, main, [this.#bridge((event: unknown) => {
      const { data, ports: moved } = event as { data: unknown; ports: readonly MessagePort[] }
      world.postMessage(data, [...moved])
    })])
    apply(ports.onclose, main, [this.#bridge(() => world.close())])
  }

  #capture(start: object | null): void {
    for (let at = start; at && !this.#snapshot.has(at); at = getPrototypeOf(at)) {
      const descriptors: Descriptors = new Map()
      for (const key of ownKeys(at)) {
        const descriptor = getOwnPropertyDescriptor(at, key)
        if (descriptor) descriptors.set(key, descriptor)
      }
      this.#snapshot.set(at, descriptors)
    }
  }

  #pristine(target: object, key: PropertyKey): PropertyDescriptor | undefined {
    if (target === this.global) {
      const own = this.#globalSnapshot.get(key)
      if (own) return own
      return this.#chain(this.#main.helper('proto') as object | null, key)
    }
    return this.#chain(getPrototypeOf(target), key)
  }

  #chain(start: object | null, key: PropertyKey): PropertyDescriptor | undefined {
    for (let at = start; at; at = getPrototypeOf(at)) {
      const found = this.#snapshot.get(at)?.get(key)
      if (found) return found
    }
    return undefined
  }

  #isMainGlobal(value: unknown): boolean {
    return value === this.global
  }

  fromMain(value: unknown, seen = new Map<object, unknown>()): unknown {
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return value
    const object = value as object
    if (this.#isMainGlobal(object)) return this.window
    if (seen.has(object)) return seen.get(object)
    const known = this.#proxies.get(object)
    if (known) return known
    if (typeof object === 'function') return this.#bridgedBack.get(object as AnyFunction) ?? this.#proxy(object)
    const copied = this.#copyIn(object, seen)
    return copied === undefined ? this.#proxy(object) : copied
  }

  #copyIn(object: object, seen: Map<object, unknown>): unknown {
    const intrinsics = this.#main_
    if (intrinsics.ports && this.#inherits(object, intrinsics.ports.proto)) return this.#portFromMain(object, intrinsics.ports)
    if (isView(object)) {
      const view = object as ArrayBufferView
      const bytes = new Uint8Array(view.buffer, view.byteOffset, view.byteLength).slice()
      const name = (TYPED as readonly string[]).find((n) => intrinsics.typed.get(n) && getPrototypeOf(object) === intrinsics.typed.get(n)!.prototype)
      const Own = (name && (globalThis as unknown as Record<string, new (b: ArrayBuffer) => unknown>)[name]) || Uint8Array
      return new Own(bytes.buffer)
    }
    const proto = getPrototypeOf(object)
    if (proto === intrinsics.ArrayBuffer.prototype) return new Uint8Array(new Uint8Array(object as ArrayBuffer)).buffer
    if (proto === intrinsics.arrayProto && Array.isArray(object)) {
      const out: unknown[] = []
      seen.set(object, out)
      const length = get(object, 'length') as number
      for (let i = 0; i < length; i++) out.push(this.fromMain(get(object, i), seen))
      return out
    }
    if (proto === intrinsics.objectProto || proto === null) {
      const out: Record<PropertyKey, unknown> = proto === null ? Object.create(null) : {}
      seen.set(object, out)
      for (const key of ownKeys(object)) {
        const descriptor = getOwnPropertyDescriptor(object, key)
        if (!descriptor?.enumerable || typeof key === 'symbol') continue
        out[key] = this.fromMain(get(object, key), seen)
      }
      return out
    }
    if (proto === intrinsics.dateProto) return new Date(apply(intrinsics.Date.prototype.getTime, object, []) as number)
    if (proto === intrinsics.regexpProto) return new RegExp(get(object, 'source') as string, get(object, 'flags') as string)
    if (proto === intrinsics.mapProto) {
      const out = new Map()
      seen.set(object, out)
      for (const [k, v] of apply(intrinsics.Map.prototype.entries, object, []) as Iterable<[unknown, unknown]>) out.set(this.fromMain(k, seen), this.fromMain(v, seen))
      return out
    }
    if (proto === intrinsics.setProto) {
      const out = new Set()
      seen.set(object, out)
      for (const v of apply(intrinsics.Set.prototype.values, object, []) as Iterable<unknown>) out.add(this.fromMain(v, seen))
      return out
    }
    if (proto === intrinsics.promiseProto) {
      return new Promise((resolve, reject) => {
        apply(intrinsics.then, object, [
          this.#bridge((v: unknown) => resolve(this.fromMain(v))),
          this.#bridge((e: unknown) => reject(this.fromMain(e))),
        ])
      })
    }
    if (this.#inherits(object, intrinsics.errorProto)) {
      const name = get(object, 'name')
      const message = get(object, 'message')
      const Own = (typeof name === 'string' && WORLD_ERRORS.get(name)) || Error
      const error = new Own(typeof message === 'string' ? message : '')
      const stack = get(object, 'stack')
      if (typeof stack === 'string') defineProperty(error, 'stack', { value: stack, configurable: true, writable: true })
      return error
    }
    return undefined
  }

  #inherits(object: object, proto: object): boolean {
    for (let at = getPrototypeOf(object); at; at = getPrototypeOf(at)) if (at === proto) return true
    return false
  }

  toMain(value: unknown, seen = new Map<object, unknown>()): unknown {
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return value
    const object = value as object
    const target = this.#targets.get(object)
    if (target) return target
    if (seen.has(object)) return seen.get(object)
    if (typeof object === 'function') return this.#bridge(object as AnyFunction)
    const intrinsics = this.#main_
    if (intrinsics.ports && typeof globalThis.MessagePort === 'function' && object instanceof globalThis.MessagePort) return this.#portToMain(object, intrinsics.ports)
    if (object instanceof Promise) {
      const settle = (resolve: AnyFunction, reject: AnyFunction) => {
        object.then(
          (v) => {
            let converted: unknown
            try {
              converted = this.toMain(v)
            } catch (error) {
              return reject(this.thrownToMain(error))
            }
            resolve(converted)
          },
          (e) => reject(this.thrownToMain(e)),
        )
      }
      return new intrinsics.Promise(this.#main.bridge(settle as AnyFunction) as ConstructorParameters<PromiseConstructor>[0])
    }
    if (isView(object)) {
      const view = object as ArrayBufferView
      const name = (TYPED as readonly string[]).find((n) => object instanceof (globalThis as unknown as Record<string, Function>)[n]!) ?? 'Uint8Array'
      const copy = this.#mainBytes(new Uint8Array(view.buffer, view.byteOffset, view.byteLength))
      return new (intrinsics.typed.get(name) ?? intrinsics.typed.get('Uint8Array')!)(copy)
    }
    if (object instanceof ArrayBuffer) return this.#mainBytes(new Uint8Array(object))
    if (Array.isArray(object)) {
      const out = new intrinsics.Array()
      seen.set(object, out)
      for (let i = 0; i < object.length; i++) defineProperty(out, i, { value: this.toMain(object[i], seen), writable: true, enumerable: true, configurable: true })
      return out
    }
    if (object instanceof Date) return new intrinsics.Date(object.getTime())
    if (object instanceof RegExp) return new intrinsics.RegExp(object.source, object.flags)
    if (object instanceof Map) {
      const out = new intrinsics.Map()
      seen.set(object, out)
      for (const [k, v] of object) apply(intrinsics.Map.prototype.set, out, [this.toMain(k, seen), this.toMain(v, seen)])
      return out
    }
    if (object instanceof Set) {
      const out = new intrinsics.Set()
      seen.set(object, out)
      for (const v of object) apply(intrinsics.Set.prototype.add, out, [this.toMain(v, seen)])
      return out
    }
    if (object instanceof Error) {
      const { name, message, stack } = object as { name: unknown; message: unknown; stack: unknown }
      const Main = (typeof name === 'string' && intrinsics.errors.get(name)) || intrinsics.errors.get('Error')!
      const error = new Main(typeof message === 'string' ? message : '')
      if (typeof stack === 'string') defineProperty(error, 'stack', { value: stack, configurable: true, writable: true })
      return error
    }
    if (typeof (object as { then?: unknown }).then === 'function' && !(object instanceof Promise)) {
      return this.toMain(Promise.resolve(object as PromiseLike<unknown>), seen)
    }
    const proto = getPrototypeOf(object)
    {
      const out = proto === null ? (apply((intrinsics.Object as unknown as ObjectConstructor).create, intrinsics.Object, [null]) as object) : new intrinsics.Object()
      seen.set(object, out)
      for (const key of Object.keys(object)) {
        const descriptor = getOwnPropertyDescriptor(object, key)!
        const field = 'value' in descriptor ? descriptor.value : get(object, key)
        defineProperty(out, key, { value: this.toMain(field, seen), writable: true, enumerable: true, configurable: true })
      }
      return out
    }
  }

  inMain<T>(run: () => T): T {
    return this.#main.enter(run)
  }

  thrownToMain(error: unknown): unknown {
    try {
      return this.toMain(error)
    } catch {
      return new (this.#main_.errors.get('Error')!)('an error from the isolated world could not cross')
    }
  }

  #mainBytes(bytes: Uint8Array): ArrayBuffer {
    const MainBytes = this.#main_.typed.get('Uint8Array')! as unknown as new (buffer: ArrayBuffer) => Uint8Array
    const copy = new this.#main_.ArrayBuffer(bytes.byteLength)
    apply(MainBytes.prototype.set, new MainBytes(copy), [bytes])
    return copy
  }

  #bridge(fn: AnyFunction): AnyFunction {
    const known = this.#bridged.get(fn)
    if (known) return known
    const membrane = this
    const made = this.#main.bridge(function (this: unknown, ...args: unknown[]) {
      try {
        return membrane.toMain(apply(fn, membrane.#receiver(this), args.map((arg) => membrane.fromMain(arg))))
      } catch (error) {
        throw membrane.thrownToMain(error)
      }
    })
    this.#bridged.set(fn, made)
    this.#bridgedBack.set(made, fn)
    return made
  }

  #proxy(target: object): object {
    const known = this.#proxies.get(target)
    if (known) return known
    const shadow = typeof target === 'function' ? function () {} : Array.isArray(target) ? [] : {}
    const membrane = this
    const isGlobal = this.#isMainGlobal(target)
    const main = this.#main
    const expandos = (): Map<PropertyKey, unknown> => {
      let found = membrane.#expandos.get(proxy)
      if (!found) membrane.#expandos.set(proxy, (found = new Map()))
      return found
    }
    const live = {
      get: (key: PropertyKey) => (isGlobal ? main.helper('get', key) : get(target, key)),
      set: (key: PropertyKey, value: unknown) => (isGlobal ? main.helper('set', key, value) : set(target, key, value)),
      has: (key: PropertyKey) => (isGlobal ? (main.helper('has', key) as boolean) : has(target, key)),
      keys: () => (isGlobal ? (main.helper('keys') as PropertyKey[]) : ownKeys(target)),
      descriptor: (key: PropertyKey) => (isGlobal ? (main.helper('descriptor', key) as PropertyDescriptor | undefined) : getOwnPropertyDescriptor(target, key)),
      define: (key: PropertyKey, descriptor: PropertyDescriptor) => (isGlobal ? (main.helper('define', key, descriptor) as boolean) : defineProperty(target, key, descriptor)),
      remove: (key: PropertyKey) => (isGlobal ? (main.helper('delete', key) as boolean) : Reflect.deleteProperty(target, key)),
      proto: () => (isGlobal ? (main.helper('proto') as object | null) : getPrototypeOf(target)),
    }
    const handler: ProxyHandler<object> = {
      get(_shadow, key) {
        const extra = membrane.#expandos.get(proxy)
        if (extra?.has(key)) return extra.get(key)
        const pristine = membrane.#pristine(target, key)
        if (pristine?.get) return membrane.fromMain(apply(pristine.get, target, []))
        if (pristine && 'value' in pristine && (typeof pristine.value === 'function' || !isGlobal)) return membrane.fromMain(pristine.value)
        return membrane.fromMain(live.get(key))
      },
      set(_shadow, key, value) {
        const pristine = membrane.#pristine(target, key)
        if (pristine?.set) {
          apply(pristine.set, target, [membrane.toMain(value)])
          return true
        }
        if (pristine?.get) return false
        if (membrane.mode === 'shared' || (!isGlobal && !pristine)) return live.set(key, membrane.toMain(value)) as boolean
        expandos().set(key, value)
        return true
      },
      has(_shadow, key) {
        return membrane.#expandos.get(proxy)?.has(key) || live.has(key)
      },
      deleteProperty(_shadow, key) {
        if (membrane.#expandos.get(proxy)?.delete(key)) return true
        return membrane.mode === 'shared' ? live.remove(key) : true
      },
      ownKeys(shadow) {
        const keys = new Set<PropertyKey>(live.keys())
        for (const key of membrane.#expandos.get(proxy)?.keys() ?? []) keys.add(key)
        for (const key of ownKeys(shadow)) if (!getOwnPropertyDescriptor(shadow, key)?.configurable) keys.add(key)
        return [...keys] as (string | symbol)[]
      },
      getOwnPropertyDescriptor(shadow, key) {
        const own = getOwnPropertyDescriptor(shadow, key)
        if (own && !own.configurable) return own
        const extra = membrane.#expandos.get(proxy)
        if (extra?.has(key)) return { value: extra.get(key), writable: true, enumerable: true, configurable: true }
        const descriptor = live.descriptor(key)
        if (!descriptor) return undefined
        const out: PropertyDescriptor = { enumerable: descriptor.enumerable ?? false, configurable: true }
        if ('value' in descriptor) {
          out.value = membrane.fromMain(descriptor.value)
          out.writable = descriptor.writable ?? false
        } else {
          out.get = descriptor.get ? (membrane.fromMain(descriptor.get) as () => unknown) : undefined
          out.set = descriptor.set ? (membrane.fromMain(descriptor.set) as (v: unknown) => void) : undefined
        }
        return out
      },
      defineProperty(_shadow, key, descriptor) {
        if (membrane.mode === 'shared') {
          const converted: PropertyDescriptor = { ...descriptor }
          if ('value' in descriptor) converted.value = membrane.toMain(descriptor.value)
          if (descriptor.get) converted.get = membrane.toMain(descriptor.get) as () => unknown
          if (descriptor.set) converted.set = membrane.toMain(descriptor.set) as (v: unknown) => void
          return live.define(key, converted)
        }
        expandos().set(key, 'value' in descriptor ? descriptor.value : descriptor.get?.call(proxy))
        return true
      },
      getPrototypeOf() {
        return membrane.fromMain(live.proto()) as object | null
      },
      setPrototypeOf() {
        return false
      },
      isExtensible() {
        return true
      },
      preventExtensions() {
        return false
      },
      apply(_shadow, thisArg, args) {
        try {
          const receiver = membrane.toMain(thisArg)
          const given = args.map((arg) => membrane.toMain(arg))
          return membrane.fromMain(main.enter(() => apply(target as AnyFunction, receiver, given)))
        } catch (error) {
          throw membrane.fromMain(error)
        }
      },
      construct(_shadow, args) {
        try {
          const given = args.map((arg) => membrane.toMain(arg))
          return membrane.fromMain(main.enter(() => construct(target as new (...a: unknown[]) => object, given))) as object
        } catch (error) {
          throw membrane.fromMain(error)
        }
      },
    }
    const proxy: object = new Proxy(shadow, handler)
    this.#proxies.set(target, proxy)
    this.#targets.set(proxy, target)
    return proxy
  }

  exposeInMainWorld(key: string, value: unknown): void {
    if (this.#main.helper('has', key)) throw new Error('Cannot bind an API on top of an existing property on the window object')
    const descriptor = new this.#main_.Object()
    for (const [field, setting] of [['value', this.toMain(value)], ['enumerable', true], ['configurable', false], ['writable', false]] as const) {
      defineProperty(descriptor, field, { value: setting, writable: true, enumerable: true, configurable: true })
    }
    const done = this.#main.helper('define', key, descriptor)
    if (!done) throw new Error(`Cannot bind an API on the window object as ${key}`)
  }
}
