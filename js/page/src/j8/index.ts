import { install } from '@acde/dom'
import type { DomNative, HostNative } from '@acde/dom'
import type { WebInit } from '../contract'
import { Frame } from '../frame'
import { Host } from '../host'
import type { NativeSurface, RawShellEvent } from '../native'
import { PageSource } from '../page'
import type { WindowList } from '../remote'
import { bindNatives, type Natives } from '../sys/natives'

interface J8Host {
  init(): WebInit
  createDocument(width: number, height: number, scale: number, look: { resources: WebInit['resources']; dark: boolean }): void
  now(): number
  timeOrigin(): number
  clock(): number
  sleep(ms: number): Promise<void>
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

interface J8Natives {
  readonly host: J8Host
  readonly dom: DomNative
  readonly surface: J8Surface
}

class Timers {
  readonly #live = new Map<number, () => void>()
  #next = 1
  ended: () => void = () => {}

  constructor(readonly sleep: (ms: number) => Promise<void>) {}

  set(ms: number, callback: () => void): number {
    const id = this.#next++
    this.#live.set(id, callback)
    void this.sleep(ms).then(() => {
      const due = this.#live.get(id)
      if (!due) return
      this.#live.delete(id)
      try {
        due()
      } finally {
        this.ended()
      }
    })
    return id
  }

  clear(id: number): void {
    this.#live.delete(id)
  }
}

function unsupported(what: string): never {
  throw new Error(`${what} is not available on j8 yet`)
}

function hostOf(n: J8Host, timers: Timers): HostNative {
  return {
    now: () => n.now(),
    timeOrigin: () => n.timeOrigin(),
    setTimer: (ms, callback) => timers.set(ms, callback),
    clearTimer: (id) => timers.clear(id),
    refTimer: () => {},
    queueMicrotask: (callback) => void Promise.resolve().then(callback),
    requestFrame: () => {},
    reportError: (error) => n.print(2, `page error: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`),
    print: (level, text) => n.print(level, text),
    log: (level, target, text) => n.log(level, target, text),
    logEnabled: (level, target) => n.logEnabled(level, target),
    clock: () => n.clock(),
    importModule: (url) => import(url),
    defineModule: () => {},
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

function surfaceOf(n: J8Surface, frame: number): NativeSurface {
  const shape = n.claim(frame)
  const nothing = () => {}
  return {
    ...shape,
    pump: () => n.pump(),
    wait: () => n.wait(),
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
  const timers = new Timers((ms) => n.host.sleep(ms))
  const host = hostOf(n.host, timers)
  bindNatives({ host } as unknown as Natives)
  const init = n.host.init()
  Host.label = init.name
  n.host.createDocument(init.width, init.height, init.scale, { resources: init.resources, dark: init.dark === true })
  const dom = own(n.dom)
  const surface = surfaceOf(n.surface, Frame.height(init.app, init.titlebar))
  host.requestFrame = () => surface.requestFrame()
  const options = { url: init.url ?? `${PageSource.ORIGIN}/`, ...init.languages, ...init.navigator, ...(init.screen && { screen: init.screen }) }
  const page = install(globalThis, dom, host, options)
  timers.ended = () => page.endTask()
  const web = new Host(page, dom, init.scale, undefined, windows)
  const entry = init.app?.entry ?? '/'
  const bytes = host.readAsset(`${PageSource.ORIGIN}${entry}`)
  const html = bytes ? host.decode(bytes, 'utf-8', false, false) : PageSource.window(init.app!, init.theme ?? '')
  await page.loadPage(html)
  surface.setTitle(page.window.document.title || (init.app?.label ?? init.name))
  await web.run(surface)
  web.close()
}

boot((globalThis as unknown as { __j8_native: J8Natives }).__j8_native).catch((error: unknown) => {
  const text = error instanceof Error ? (error.stack ?? error.message) : String(error)
  ;(globalThis as unknown as { __j8_native: J8Natives }).__j8_native.host.print(2, `j8 page: ${text}`)
})
