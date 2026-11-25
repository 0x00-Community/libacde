import type { CompressionNative, HostNative } from '@acde/dom'
import type { WebInit } from '../contract'
import { StructuredClone } from './clone'

export interface J8Host {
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
  compression: CompressionNative
  randomUuid(): string
  moduleSource(url: string, source: string): void
  runScript(source: string, url: string): unknown
}

export type Next = [0, number] | [1, ((...args: unknown[]) => unknown) | undefined, ...unknown[]] | [2] | [3] | [4, ...unknown[]]

export interface J8Tasks {
  setTimer(ms: number): number
  clearTimer(id: number): void
  refTimer(id: number, refed: boolean): void
  ran(): void
  next(): Promise<Next>
  runMicrotasks(): void
  close(): void
}

export class Tasks {
  readonly #timers = new Map<number, () => void>()
  ended: () => void = () => {}
  report: (error: unknown) => void = () => {}
  rejected: (reason: unknown, promise: Promise<unknown>) => void = () => {}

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
    const callback = this.#timers.get(next[1])
    this.#timers.delete(next[1])
    callback?.()
  }
}

function unsupported(what: string): never {
  throw new Error(`${what} is not available on j8 yet`)
}

export function hostOf(n: J8Host, tasks: Tasks, modules: Record<string, object>, label = ''): HostNative {
  return {
    now: () => n.now(),
    timeOrigin: () => n.timeOrigin(),
    setTimer: (ms, callback) => tasks.set(ms, callback),
    clearTimer: (id) => tasks.clear(id),
    refTimer: (id, refed) => tasks.n.refTimer(id, refed),
    queueMicrotask: (callback) => void Promise.resolve().then(callback),
    runMicrotasks: () => tasks.n.runMicrotasks(),
    requestFrame: () => {},
    reportError: (error) => n.print(2, logLine(label, 'page error', error)),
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
    compression: n.compression,
  }
}

type Reporter = (error: unknown, promise?: Promise<unknown>) => void

export function reportingHost(n: J8Host, tasks: Tasks, modules: Record<string, object>, label = ''): HostNative & { setReporter(fn: Reporter): void } {
  let reporter: Reporter | null = null
  const host = {
    ...hostOf(n, tasks, modules, label),
    setReporter: (fn: Reporter) => {
      reporter = fn
    },
  }
  tasks.report = (error) => (reporter ? reporter(error) : host.reportError(error))
  tasks.rejected = (reason, promise) => (reporter ? reporter(reason, promise) : n.print(2, logLine(label, 'unhandled rejection', reason)))
  return host
}

function logLine(label: string, kind: string, error: unknown): string {
  const text = error instanceof Error ? (error.stack ?? `${error.name}: ${error.message}`) : String(error)
  return `${label ? `[${label}] ` : ''}${kind}: ${text.split('\n').slice(0, 10).join('\n  ')}`
}
