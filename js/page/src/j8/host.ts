import type { CompressionNative, CryptoNative, HostNative, Reporter } from '@acde/dom'
import type { FrameInit, WebInit } from '../contract'
import { StructuredClone } from './clone'
import { bare } from '../primordials'

export interface J8Host extends Pick<HostNative, 'decode' | 'encodingName' | 'openDecoder' | 'decodeChunk' | 'closeDecoder' | 'devtoolsHandler' | 'devtoolsSend' | 'inspected' | 'addUrlAlias' | 'urlAlias' | 'urlAliases' | 'addAppScheme' | 'appSchemes'> {
  init(): WebInit | FrameInit
  env?(): Record<string, string>
  createDocument?(width: number, height: number, scale: number, look: { dark: boolean }): void
  readPage?(): string | null
  now(): number
  timeOrigin(): number
  clock(): number
  print(level: number, text: string): void
  log(level: number, target: string, text: string): void
  logEnabled(level: number, target: string): boolean
  readAsset?(url: string): Uint8Array | null
  readSourceMap?(url: string): Uint8Array | null
  parseUrl(input: string, base: string | null): ReturnType<HostNative['parseUrl']>
  encodeUtf8(text: string): Uint8Array
  random(length: number): Uint8Array
  compression: CompressionNative
  crypto: CryptoNative
  randomUuid(): string
  moduleSource(url: string, source: string): void
  defineModule(url: string, exports: object): void
  refuseModule(url: string, reason: string): void
  runScript(source: string, url: string): unknown
  runSealed(handle: number, url: string): void
}

export interface ModuleRegistry {
  define(url: string, exports: object): void
  refuse(url: string, reason: string): void
}

export const unregistered: ModuleRegistry = { define: () => {}, refuse: () => {} }

export function nativeRegistry(n: J8Host): ModuleRegistry {
  return {
    define: (url, exports) => n.defineModule(url, exports),
    refuse: (url, reason) => n.refuseModule(url, reason),
  }
}

export type Next = [0, number] | [1, ((...args: unknown[]) => unknown) | undefined, ...unknown[]] | [2] | [3] | [4, ...unknown[]]

export interface J8Tasks {
  after(ms: number, refed: boolean): [Promise<unknown>, number]
  cancel(timer: number): void
  fired(id: number): void
  ran(): void
  next(refed: boolean): Promise<Next>
  runMicrotasks(): void
  close(): void
  end(): void
}

interface Timer {
  readonly callback: () => void
  readonly due: number
  refed: boolean
  wait: number
}

export class Tasks {
  readonly #timers = new Map<number, Timer>()
  #last = 0
  ended: () => void = () => {}
  report: (error: unknown) => void = () => {}
  rejected: (reason: unknown, promise: Promise<unknown>) => void = () => {}

  constructor(
    readonly n: J8Tasks,
    readonly now: () => number,
    readonly keepsAlive = true,
  ) {}

  set(ms: number, callback: () => void, refed = true): number {
    const id = ++this.#last
    const timer = { callback, due: this.now() + Math.max(0, ms), refed, wait: 0 }
    this.#timers.set(id, timer)
    this.#arm(id, timer)
    return id
  }

  clear(id: number): void {
    const timer = this.#timers.get(id)
    if (!timer) return
    this.#timers.delete(id)
    this.n.cancel(timer.wait)
  }

  ref(id: number, refed: boolean): void {
    const timer = this.#timers.get(id)
    if (!timer || timer.refed === refed) return
    timer.refed = refed
    this.n.cancel(timer.wait)
    this.#arm(id, timer)
  }

  #arm(id: number, timer: Timer): void {
    const [fired, wait] = this.n.after(timer.due - this.now(), timer.refed)
    timer.wait = wait
    void fired.then(() => {
      if (this.#timers.get(id)?.wait !== wait) return
      if (this.keepsAlive) {
        this.n.fired(id)
      } else {
        this.#handle([0, id])
      }
    })
  }

  async run(): Promise<void> {
    for (;;) {
      const next = await this.n.next(this.keepsAlive)
      if (next[0] === 3) break
      this.#handle(next)
    }
    for (const timer of this.#timers.values()) this.n.cancel(timer.wait)
    this.#timers.clear()
  }

  #handle(next: Next): void {
    try {
      this.#one(next)
    } catch (error) {
      this.report(error)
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
    if (next[0] === 4) {
      for (let i = 1; i + 1 < next.length; i += 2) {
        try {
          this.rejected(next[i], next[i + 1] as Promise<unknown>)
        } catch (error) {
          this.report(error)
        }
      }
      return
    }
    if (next[0] === 0) {
      const timer = this.#timers.get(next[1])
      this.#timers.delete(next[1])
      timer?.callback()
    }
  }
}

export function hostOf(n: J8Host, tasks: Tasks, modules: ModuleRegistry, label = ''): HostNative {
  return bare({
    now: () => n.now(),
    timeOrigin: () => n.timeOrigin(),
    setTimer: (ms, callback, refed) => tasks.set(ms, callback, refed),
    clearTimer: (id) => tasks.clear(id),
    refTimer: (id, refed) => tasks.ref(id, refed),
    queueMicrotask: (callback) => void Promise.resolve().then(callback),
    runMicrotasks: () => tasks.n.runMicrotasks(),
    requestFrame: () => {},
    reportError: (error) => n.print(2, logLine(label, 'page error', error)),
    print: (level, text) => n.print(level, text),
    log: (level, target, text) => n.log(level, target, text),
    logEnabled: (level, target) => n.logEnabled(level, target),
    clock: () => n.clock(),
    importModule: (url) => import(url),
    defineModule: (url, exports) => modules.define(url, exports),
    refuseModule: (url, reason) => modules.refuse(url, reason),
    runModule: (source, url) => {
      n.moduleSource(url, source)
      return import(url)
    },
    runScript: (source, url) => n.runScript(source, url),
    runSealed: (handle, url) => n.runSealed(handle, url),
    readAsset: (url) => n.readAsset?.(url) ?? null,
    encodeUtf8: (text) => n.encodeUtf8(text),
    decode: (bytes, label, fatal, ignoreBom) => n.decode(bytes, label, fatal, ignoreBom),
    encodingName: (label) => n.encodingName(label),
    openDecoder: (encoding, fatal, ignoreBom) => n.openDecoder(encoding, fatal, ignoreBom),
    decodeChunk: (id, bytes, last) => n.decodeChunk(id, bytes, last),
    closeDecoder: (id) => n.closeDecoder(id),
    parseUrl: (input, base) => n.parseUrl(input, base),
    serialize: (value) => StructuredClone.serialize(value),
    deserialize: (bytes) => StructuredClone.deserialize(bytes),
    cloneHooks: (brand, revive, write) => StructuredClone.hooks(brand, revive, write),
    randomBytes: (buffer) => buffer.set(n.random(buffer.length)),
    randomUUID: () => n.randomUuid(),
    devtoolsHandler: n.devtoolsHandler,
    devtoolsSend: n.devtoolsSend,
    inspected: n.inspected,
    addUrlAlias: n.addUrlAlias,
    urlAlias: n.urlAlias,
    urlAliases: n.urlAliases,
    addAppScheme: n.addAppScheme,
    appSchemes: n.appSchemes,
    compression: n.compression,
    crypto: n.crypto,
  })
}

export function reportingHost(n: J8Host, tasks: Tasks, modules: ModuleRegistry, label = ''): HostNative & { setReporter(fn: Reporter): void } {
  let reporter: Reporter | null = null
  const host = bare({
    ...hostOf(n, tasks, modules, label),
    setReporter: (fn: Reporter) => {
      reporter = fn
    },
  })
  tasks.report = (error) => (reporter ? reporter(error) : host.reportError(error))
  tasks.rejected = (reason, promise) => (reporter ? reporter(reason, promise) : n.print(2, logLine(label, 'unhandled rejection', reason)))
  return host
}

function logLine(label: string, kind: string, error: unknown): string {
  const text = error instanceof Error ? (error.stack ?? `${error.name}: ${error.message}`) : String(error)
  return `${label ? `[${label}] ` : ''}${kind}: ${text.split('\n').slice(0, 10).join('\n  ')}`
}
