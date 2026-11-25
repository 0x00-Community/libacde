import type { AudioNative, BackendTransport, DomNative, GpuNative, HostNative, StorageNative, WebglNative } from '@acde/dom'
import type { WebInit } from '../contract'
import type { ModuleNatives } from '../modules/index'
import type { ImeNatives } from '../ime'
import type { SurfaceNatives } from '../native'
import boot, { type WebNatives } from '../worker'
import { StructuredClone } from './clone'

interface J8Host {
  init(): WebInit
  env?(): Record<string, string>
  createDocument(width: number, height: number, scale: number, look: { resources: WebInit['resources']; dark: boolean }): void
  now(): number
  timeOrigin(): number
  clock(): number
  print(level: number, text: string): void
  log(level: number, target: string, text: string): void
  logEnabled(level: number, target: string): boolean
  readAsset(url: string): Uint8Array | undefined
  parseUrl(input: string, base: string | null): ReturnType<HostNative['parseUrl']>
  encodeUtf8(text: string): Uint8Array
  decode(bytes: Uint8Array, label: string, fatal: boolean, ignoreBom: boolean): string
  random(length: number): Uint8Array
  randomUuid(): string
  moduleSource(url: string, source: string): void
  runScript(source: string, url: string): unknown
}

type Next = [0, number] | [1, ((...args: unknown[]) => unknown) | undefined, ...unknown[]] | [2] | [3]

interface J8Tasks {
  setTimer(ms: number): number
  clearTimer(id: number): void
  ran(): void
  next(): Promise<Next>
  runMicrotasks(): void
  close(): void
}

interface J8Natives extends ModuleNatives {
  readonly storage?: StorageNative
  readonly webgl?: WebglNative
  readonly gpu?: GpuNative
  readonly audio?: AudioNative
  readonly host: J8Host
  readonly tasks: J8Tasks
  readonly dom: DomNative
  readonly surface: SurfaceNatives
  readonly ime?: ImeNatives
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly port?: WebNatives['port']
}

class Tasks {
  readonly #timers = new Map<number, () => void>()
  ended: () => void = () => {}
  report: (error: unknown) => void = () => {}

  constructor(readonly n: J8Tasks) {}

  set(ms: number, callback: () => void): number {
    const id = this.n.setTimer(ms)
    this.#timers.set(id, callback)
    return id
  }

  clear(id: number): void {
    this.#timers.delete(id)
    this.n.clearTimer(id)
  }

  async run(): Promise<void> {
    for (;;) {
      const next = await this.n.next()
      if (next[0] === 3) return
      try {
        this.#one(next)
      } catch (error) {
        this.report(error)
      }
    }
  }

  #one(next: Next): void {
    if (next[0] === 1) {
      next[1]?.(...next.slice(2))
      return
    }
    if (next[0] === 2) {
      this.ended()
      return
    }
    if (next[0] === 3) return
    const callback = this.#timers.get(next[1])
    this.#timers.delete(next[1])
    callback?.()
  }
}

function unsupported(what: string): never {
  throw new Error(`${what} is not available on j8 yet`)
}

function hostOf(n: J8Host, tasks: Tasks, modules: Record<string, object>): HostNative {
  return {
    now: () => n.now(),
    timeOrigin: () => n.timeOrigin(),
    setTimer: (ms, callback) => tasks.set(ms, callback),
    clearTimer: (id) => tasks.clear(id),
    refTimer: () => {},
    queueMicrotask: (callback) => void Promise.resolve().then(callback),
    runMicrotasks: () => tasks.n.runMicrotasks(),
    requestFrame: () => {},
    reportError: (error) => n.print(2, `page error: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`),
    print: (level, text) => n.print(level, text),
    log: (level, target, text) => n.log(level, target, text),
    logEnabled: (level, target) => n.logEnabled(level, target),
    clock: () => n.clock(),
    importModule: (url) => import(url),
    defineModule: (url, exports) => {
      modules[url] = exports
    },
    refuseModule: () => {},
    runModule: (source, url) => {
      n.moduleSource(url, source)
      return import(url)
    },
    runScript: (source, url) => n.runScript(source, url),
    readAsset: (url) => n.readAsset(url) ?? null,
    encodeUtf8: (text) => n.encodeUtf8(text),
    decode: (bytes, label, fatal, ignoreBom) => n.decode(bytes, label, fatal, ignoreBom),
    encodingName: (label) => (/^\s*utf-?8\s*$/i.test(label) ? 'utf-8' : null),
    openDecoder: () => unsupported('streaming TextDecoder'),
    decodeChunk: () => unsupported('streaming TextDecoder'),
    closeDecoder: () => {},
    parseUrl: (input, base) => n.parseUrl(input, base),
    serialize: (value) => StructuredClone.serialize(value),
    deserialize: (bytes) => StructuredClone.deserialize(bytes),
    cloneHooks: (brand, revive) => StructuredClone.hooks(brand, revive),
    randomBytes: (buffer) => buffer.set(n.random(buffer.length)),
    randomUUID: () => n.randomUuid(),
    digest: () => Promise.reject(new Error('crypto.subtle.digest is not available on j8 yet')),
  }
}

function own<T extends object>(natives: T): T {
  const methods = Object.getOwnPropertyNames(natives).map((name) => [name, (natives as Record<string, unknown>)[name]] as const)
  return Object.fromEntries(methods.map(([name, f]) => [name, typeof f === 'function' ? f.bind(natives) : f])) as T
}

const unconnected: WebNatives['port'] = { post: () => {}, onMessage: () => {} }

function webNatives(n: J8Natives, tasks: Tasks): WebNatives {
  const modules: Record<string, object> = {}
  Object.assign(n, { modules })
  let reporter: ((error: unknown, promise?: Promise<unknown>) => void) | null = null
  const host = {
    ...hostOf(n.host, tasks, modules),
    onTaskEnd: (fn: () => void) => {
      tasks.ended = fn
    },
    setReporter: (fn: (error: unknown, promise?: Promise<unknown>) => void) => {
      reporter = fn
    },
  }
  tasks.report = (error) => (reporter ? reporter(error) : host.reportError(error))
  return {
    ...n,
    host,
    port: n.port ?? unconnected,
    init: n.host.init(),
    env: n.host.env?.() ?? {},
    createDocument: (width, height, scale, look) => {
      n.host.createDocument(width, height, scale, look)
      return own(n.dom)
    },
    beforeWait: () => n.tasks.ran(),
  }
}

const natives = (globalThis as unknown as { __j8_native: J8Natives }).__j8_native
const tasks = new Tasks(natives.tasks)
const web = webNatives(natives, tasks)
void tasks.run()
boot(web)
  .catch((error: unknown) => {
    const text = error instanceof Error ? (error.stack ?? error.message) : String(error)
    natives.host.print(2, `j8 page: ${text}`)
  })
  .finally(() => natives.tasks.close())
