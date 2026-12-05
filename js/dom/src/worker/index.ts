import type { CodecsNative, ErrorPlace, HostNative } from '../native'
import { installCore } from '../core'
import { installBackendTransport, type BackendTransport } from '../core/backend'
import { defineHandlers, type ErrorEvent, EventTarget, fire, MessageEvent, PromiseRejectionEvent, uncaughtError } from '../core/event'
import { DOMException } from '../core/exception'
import { globalMembers, globals, host, illegal, KEY, report, setReport, tag } from '../core/host'
import { unserializable } from '../core/clone'
import { ImageData } from '../core/imagedata'
import { cloneFailure, MessagePort, transferList, transferring } from '../core/message'
import { exchangeSync, fetch, moduleBytes, moduleSource, net, Request, Response, route, unreachable } from '../core/net'
import { EventSource } from '../core/net/eventsource'
import { Headers } from '../core/net/headers'
import { WebSocket } from '../core/net/websocket'
import { XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload } from '../core/net/xhr'
import {
  CompressionStream,
  DecompressionStream,
  ReadableStream,
  ReadableStreamDefaultController,
  ReadableStreamDefaultReader,
  TextDecoderStream,
  TextEncoderStream,
  TransformStream,
  TransformStreamDefaultController,
  WritableStream,
  WritableStreamDefaultController,
  WritableStreamDefaultWriter,
} from '../core/streams'
import { objectUrlOrigin, URL } from '../core/url'
import { createImageBitmap, ImageBitmap, OffscreenCanvas, useOffscreenNative, type OffscreenNative } from '../dom/bitmap'
import { VideoColorSpace, VideoFrame } from '../dom/videoframe'
import { installWebCodecs } from '../media/webcodecs/index'
import { CanvasGradient, canvases, CanvasPattern, OffscreenContext2d, Path2D, TextMetrics } from '../dom/canvas'
import { DOMMatrix, DOMMatrixReadOnly, DOMPoint, DOMPointReadOnly, DOMQuad, DOMRect, DOMRectReadOnly } from '../dom/geometry'
import { installWebgl, webglContexts, type WebglNative } from '../webgl/index'
import type { WorkerEnv } from '../core/worker'

export interface WorkerSideNative {
  post(message: unknown, transfer: unknown[]): void
  onEvent(fn: (kind: string, payload: unknown) => void): void
  close(): void
  error(message: string, filename: string, lineno: number, colno: number): void
  wantFrame(): void
}

export interface WorkerNatives {
  readonly worker: WorkerSideNative
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly offscreen: OffscreenNative
  readonly webgl: WebglNative
  readonly codecs?: CodecsNative
}

function animationFrames(want: () => void) {
  let next = 1
  let pending = new Map<number, (time: number) => void>()
  return {
    request(callback: unknown): number {
      if (typeof callback !== 'function') {
        const what = "Failed to execute 'requestAnimationFrame' on 'DedicatedWorkerGlobalScope'"
        throw new TypeError(`${what}: The callback provided as parameter 1 is not a function.`)
      }
      if (pending.size === 0) want()
      pending.set(next, callback as (time: number) => void)
      return next++
    },
    cancel(id: number): void {
      pending.delete(id)
    },
    run(time: number): void {
      const batch = pending
      pending = new Map()
      for (const callback of batch.values()) {
        try {
          callback(time)
        } catch (error) {
          report(error)
        }
      }
    },
  }
}

const ENV = Symbol('env')

type ScopeEnv = WorkerEnv & { readonly module: boolean }

export class WorkerLocation {
  readonly #url: URL

  constructor(token: unknown, href: string) {
    illegal(token)
    this.#url = new URL(href)
  }

  get href(): string {
    return this.#url.href
  }
  get origin(): string {
    return this.#url.origin
  }
  get protocol(): string {
    return this.#url.protocol
  }
  get host(): string {
    return this.#url.host
  }
  get hostname(): string {
    return this.#url.hostname
  }
  get port(): string {
    return this.#url.port
  }
  get pathname(): string {
    return this.#url.pathname
  }
  get search(): string {
    return this.#url.search
  }
  get hash(): string {
    return this.#url.hash
  }
  toString(): string {
    return this.#url.href
  }
}
tag(WorkerLocation)

export class WorkerNavigator {
  readonly [ENV]: WorkerEnv

  constructor(token: unknown, env: WorkerEnv) {
    illegal(token)
    this[ENV] = env
  }

  get userAgent(): string {
    return this[ENV].userAgent
  }
  get appVersion(): string {
    return this[ENV].userAgent.replace(/^Mozilla\//, '')
  }
  get appName(): string {
    return 'Netscape'
  }
  get appCodeName(): string {
    return 'Mozilla'
  }
  get product(): string {
    return 'Gecko'
  }
  get platform(): string {
    return this[ENV].platform
  }
  get language(): string {
    return this[ENV].language
  }
  get languages(): readonly string[] {
    return Object.freeze([...this[ENV].languages])
  }
  get hardwareConcurrency(): number {
    return this[ENV].hardwareConcurrency
  }
  get onLine(): boolean {
    return true
  }
}
tag(WorkerNavigator)

unserializable(WorkerLocation)
unserializable(WorkerNavigator)

export class WorkerGlobalScope extends EventTarget {
  constructor(token?: unknown) {
    illegal(token)
    super()
  }
}
defineHandlers(WorkerGlobalScope.prototype, ['error', 'languagechange', 'offline', 'online', 'rejectionhandled', 'unhandledrejection'])
tag(WorkerGlobalScope)

export class DedicatedWorkerGlobalScope extends WorkerGlobalScope {}
defineHandlers(DedicatedWorkerGlobalScope.prototype, ['message', 'messageerror'])
tag(DedicatedWorkerGlobalScope)

export interface WorkerScope {
  load(env: ScopeEnv, source: string): Promise<void>
}

export function installWorkerScope(
  global: typeof globalThis,
  hostNative: HostNative & { onTaskEnd?(fn: () => void): void },
  { worker, backend, offscreen, webgl, codecs }: WorkerNatives,
): WorkerScope {
  installCore(global, hostNative)
  useOffscreenNative(offscreen)
  hostNative.onTaskEnd?.(() => {
    webglContexts.present()
    webglContexts.endTask()
    canvases.flush()
    offscreen.present()
  })
  const frames = animationFrames(() => worker.wantFrame())
  Object.setPrototypeOf(global, DedicatedWorkerGlobalScope.prototype)
  let env: ScopeEnv | null = null
  let workerLocation: WorkerLocation | null = null
  let workerNavigator: WorkerNavigator | null = null
  let closing = false
  const self = () => global
  for (const [name, get] of [
    ['self', self],
    ['location', () => workerLocation],
    ['navigator', () => workerNavigator],
    ['name', () => env?.name ?? ''],
  ] as const) {
    Object.defineProperty(global, name, { get, configurable: true, enumerable: true })
  }
  globals(global, {
    WorkerGlobalScope, DedicatedWorkerGlobalScope, WorkerLocation, WorkerNavigator,
    Headers, Request, Response, XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload, WebSocket, EventSource,
    ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter,
    WritableStreamDefaultController, TransformStream, TransformStreamDefaultController, TextDecoderStream, TextEncoderStream,
    CompressionStream, DecompressionStream, ImageData,
    OffscreenCanvas, OffscreenCanvasRenderingContext2D: OffscreenContext2d, ImageBitmap, CanvasGradient, CanvasPattern, Path2D, TextMetrics,
    DOMMatrix, DOMMatrixReadOnly, DOMPoint, DOMPointReadOnly, DOMQuad, DOMRect, DOMRectReadOnly,
  })
  globalMembers(global, {
    fetch,
    createImageBitmap,
    requestAnimationFrame: (callback: unknown) => frames.request(callback),
    cancelAnimationFrame: (id: number) => frames.cancel(id),
    postMessage(message: unknown, options?: unknown): void {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'postMessage' on 'DedicatedWorkerGlobalScope': 1 argument required, but only 0 present.")
      const transfer = transferList(options)
      if (transfer.some((item) => item instanceof MessagePort)) {
        throw new DOMException("Failed to execute 'postMessage' on 'DedicatedWorkerGlobalScope': transferring a MessagePort is not supported yet.", 'DataCloneError')
      }
      try {
        transferring(transfer, (rest) => worker.post(message, rest))
      } catch (error) {
        throw cloneFailure(error)
      }
    },
    close(): void {
      closing = true
      worker.close()
    },
    importScripts(...urls: unknown[]): void {
      const base = workerLocation?.href ?? net.base()
      const resolved = urls.map((url) => {
        try {
          return new URL(String(url), base).href
        } catch {
          throw new DOMException(`Failed to execute 'importScripts' on 'WorkerGlobalScope': The URL '${String(url)}' is invalid.`, 'SyntaxError')
        }
      })
      if (env && resolved.length > 0 && env.module) {
        throw new TypeError("Failed to execute 'importScripts' on 'WorkerGlobalScope': Module scripts don't support importScripts().")
      }
      const failed = (url: string, why: string): DOMException =>
        new DOMException(`Failed to execute 'importScripts' on 'WorkerGlobalScope': The script at '${url}' failed to load: ${why}.`, 'NetworkError')
      for (const url of resolved) {
        const routed = route(url, 'GET')
        if (!routed) throw failed(url, unreachable(url))
        if ('asset' in routed) {
          host.runScript(host.decode(routed.asset.bytes, 'utf-8', false, false), url)
          continue
        }
        // served by the backend: fetched and run before importScripts returns, the worker's thread waiting for it
        let loaded: ReturnType<typeof exchangeSync>
        try {
          const request = { url, method: 'GET', headers: [], body: null, redirect: 'follow', credentials: 'same-origin', mode: 'script' }
          loaded = exchangeSync(routed.target, request, 'fetch')
        } catch (error) {
          throw failed(url, String((error as Error)?.message ?? error))
        }
        const { head, body } = loaded
        if (head.status < 200 || head.status > 299) throw failed(url, `HTTP ${head.status}`)
        host.runScript(host.decode(body, 'utf-8', false, false), head.url || url)
      }
    },
  })
  globals(global, installWebgl(webgl))
  globals(global, { VideoFrame, VideoColorSpace })
  if (codecs) globals(global, installWebCodecs(codecs))
  hostNative.setModuleSource?.(moduleSource)
  hostNative.setModuleBytes?.(moduleBytes)

  let reporting = false
  const nested: ErrorEvent[] = []
  const forward = (event: ErrorEvent): void => worker.error(event.message, event.filename, event.lineno, event.colno)
  const uncaught = (error: unknown, at?: ErrorPlace): void => {
    const event = uncaughtError(error, at, workerLocation?.href ?? '')
    if (reporting) return void nested.push(event)
    reporting = true
    try {
      if (fire(global as unknown as EventTarget, event)) forward(event)
    } finally {
      reporting = false
      for (const later of nested.splice(0)) forward(later)
    }
  }
  setReport((error) => uncaught(error))
  hostNative.setReporter?.((error, promise, at) => {
    if (!promise) return uncaught(error, at)
    const event = new PromiseRejectionEvent('unhandledrejection', { promise, reason: error, cancelable: true })
    if (fire(global as unknown as EventTarget, event)) hostNative.reportError(error)
  })

  let ready = false
  const early: [string, unknown][] = []
  const deliver = (kind: string, payload: unknown): void => {
    if (closing) return
    if (kind === 'message') fire(global as unknown as EventTarget, new MessageEvent('message', { data: payload }))
    else if (kind === 'messageerror') fire(global as unknown as EventTarget, new MessageEvent('messageerror'))
    else if (kind === 'frame') frames.run(payload as number)
  }
  worker.onEvent((kind, payload) => {
    if (kind === 'load') {
      const { url, source, module, env: given } = payload as { url: string; source: string; module: boolean; env: string }
      const env = JSON.parse(given) as WorkerEnv
      for (const [name, standard] of env.schemes ?? []) hostNative.addAppScheme?.(name, standard)
      for (const [from, to] of env.aliases ?? []) hostNative.addUrlAlias?.(from, to, new URL(to).origin)
      void scope.load({ ...env, url, module }, source)
      return
    }
    if (!ready) early.push([kind, payload])
    else deliver(kind, payload)
  })

  const scope: WorkerScope = {
    async load(given, source) {
      env = given
      workerLocation = new WorkerLocation(KEY, given.url)
      workerNavigator = new WorkerNavigator(KEY, given)
      objectUrlOrigin.value = given.origin
      net.url = () => given.url
      net.base = () => given.url
      if (backend) installBackendTransport({ ...backend, port: given.backendPort })
      const flush = (): void => {
        ready = true
        for (const [kind, payload] of early.splice(0)) deliver(kind, payload)
      }
      try {
        if (given.module) {
          const evaluation = host.runModule(source, given.url)
          flush()
          await evaluation
        } else {
          host.runScript(source, given.url)
          flush()
        }
      } catch (error) {
        flush()
        uncaught(error)
      }
    },
  }
  return scope
}
