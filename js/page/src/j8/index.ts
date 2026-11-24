import { install, installBackendTransport } from '@acde/dom'
import type { BackendTransport, DomNative, GpuNative, HostNative, StorageNative, WebglNative } from '@acde/dom'
import type { WebInit } from '../contract'
import { Frame } from '../frame'
import { Host } from '../host'
import { nativeModules, type ModuleNatives } from '../modules/index'
import { Notices } from '../notices'
import type { NativeSurface, RawShellEvent } from '../native'
import { PageSource } from '../page'
import type { WindowList } from '../remote'
import { bindNatives, type Natives } from '../sys/natives'
import { WatchFeed } from '../watched'

interface J8Host {
  init(): WebInit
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
}

interface SurfaceShape {
  window: number
  hosted: boolean
  hostControls: boolean
  minimizable: boolean
  pointerLock: boolean
  imeFloat: boolean
  contentOffset: [number, number]
}

interface J8Surface {
  claim(frame: number): SurfaceShape
  pump(): RawShellEvent[]
  wait(): Promise<void>
  requestFrame(): void
  setTitle(title: string): void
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
  readonly host: J8Host
  readonly tasks: J8Tasks
  readonly dom: DomNative
  readonly surface: J8Surface
  readonly backend?: Omit<BackendTransport, 'port'>
}

class Tasks {
  readonly #timers = new Map<number, () => void>()
  ended: () => void = () => {}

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

  async run(report: (error: unknown) => void): Promise<void> {
    for (;;) {
      const next = await this.n.next()
      if (next[0] === 3) return
      try {
        this.#one(next)
      } catch (error) {
        report(error)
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
    runScript: (source) => (0, eval)(source),
    readAsset: (url) => n.readAsset(url) ?? null,
    encodeUtf8: (text) => n.encodeUtf8(text),
    decode: (bytes, label, fatal, ignoreBom) => n.decode(bytes, label, fatal, ignoreBom),
    encodingName: (label) => (/^\s*utf-?8\s*$/i.test(label) ? 'utf-8' : null),
    openDecoder: () => unsupported('streaming TextDecoder'),
    decodeChunk: () => unsupported('streaming TextDecoder'),
    closeDecoder: () => {},
    parseUrl: (input, base) => n.parseUrl(input, base),
    serialize: (value) => n.encodeUtf8(JSON.stringify(value) ?? 'null'),
    deserialize: (bytes) => JSON.parse(n.decode(bytes, 'utf-8', false, false)),
    randomBytes: (buffer) => buffer.set(n.random(buffer.length)),
    randomUUID: () => n.randomUuid(),
    digest: () => Promise.reject(new Error('crypto.subtle.digest is not available on j8 yet')),
  }
}

function surfaceOf(n: J8Surface, frame: number, ran: () => void): NativeSurface {
  const shape = n.claim(frame)
  const nothing = () => {}
  return {
    ...shape,
    pump: () => n.pump(),
    wait: () => {
      ran()
      return n.wait()
    },
    requestFrame: () => n.requestFrame(),
    setTitle: (title) => n.setTitle(title),
    setClipboard: nothing,
    clipboardTypes: () => Promise.resolve([]),
    readClipboard: () => Promise.resolve(null),
    startDrag: nothing,
    requestMode: nothing,
    requestState: nothing,
    setGrabHint: nothing,
    setBackdrop: nothing,
    requestActivate: nothing,
    requestGrab: nothing,
    releaseGrab: nothing,
    openPanel: () => false,
    placePanel: nothing,
    closePanel: nothing,
  }
}

function own<T extends object>(natives: T): T {
  const methods = Object.getOwnPropertyNames(natives).map((name) => [name, (natives as Record<string, unknown>)[name]] as const)
  return Object.fromEntries(methods.map(([name, f]) => [name, typeof f === 'function' ? f.bind(natives) : f])) as T
}

const windows = { notices: { emit: () => {} }, deliver: () => {} } as unknown as WindowList

async function boot(n: J8Natives): Promise<void> {
  const tasks = new Tasks(n.tasks)
  const modules: Record<string, object> = {}
  Object.assign(n, { modules })
  const host = hostOf(n.host, tasks, modules)
  bindNatives({ host } as unknown as Natives)
  const init = n.host.init()
  Host.label = init.name
  n.host.createDocument(init.width, init.height, init.scale, { resources: init.resources, dark: init.dark === true })
  const dom = own(n.dom)
  const surface = surfaceOf(n.surface, Frame.height(init.app, init.titlebar), () => n.tasks.ran())
  host.requestFrame = () => surface.requestFrame()
  const options = {
    url: init.url ?? `${PageSource.ORIGIN}/`,
    ...init.languages,
    ...init.navigator,
    ...(init.screen && { screen: init.screen }),
    ...(n.storage && { storage: n.storage }),
    ...(n.webgl && { webgl: n.webgl }),
    ...(n.gpu && { gpu: n.gpu }),
  }
  const page = install(globalThis, dom, host, options)
  tasks.ended = () => page.endTask()
  const given = nativeModules(n, {
    language: () => init.languages?.language,
    power: new WatchFeed(),
    roots: new Notices(),
    unlend: () => Promise.reject(new Error('acde:fs revoke is not available on j8 yet')),
    lentFile: () => null,
  })
  for (const [name, value] of Object.entries(given)) host.defineModule(`acde:${name}`, { [name]: value, default: value })
  void tasks.run((error) => host.reportError(error))
  if (n.backend) installBackendTransport({ ...n.backend, port: init.kind === 'window' && init.app?.backend ? init.app.backend.port : null })
  const web = new Host(page, dom, init.scale, undefined, windows)
  const entry = init.app?.entry ?? '/'
  const bytes = host.readAsset(`${PageSource.ORIGIN}${entry}`)
  const html = bytes ? host.decode(bytes, 'utf-8', false, false) : PageSource.window(init.app!, init.theme ?? '')
  await page.loadPage(html)
  surface.setTitle(page.window.document.title || (init.app?.label ?? init.name))
  await web.run(surface)
  web.close()
}

const natives = (globalThis as unknown as { __j8_native: J8Natives }).__j8_native
boot(natives)
  .catch((error: unknown) => {
    const text = error instanceof Error ? (error.stack ?? error.message) : String(error)
    natives.host.print(2, `j8 page: ${text}`)
  })
  .finally(() => natives.tasks.close())
