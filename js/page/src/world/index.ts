import type { HostNative } from '@acde/dom'
import type { BackendTransport } from '@acde/dom'
import { installWorldScope, WORLD_OWN } from '@acde/dom/world'
import { Membrane, type MainSide, type WorldMode } from './membrane'

export interface WorldOptions {
  readonly origin: string
  readonly backendPort: number | null
  readonly mode: WorldMode
  readonly importInMain: (url: string) => Promise<unknown>
}

export interface WorldNatives {
  readonly host: HostNative
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly main: MainSide['helper']
  readonly bridge: MainSide['bridge']
  readonly enter: MainSide['enter']
  readonly mainFunction: (source: string) => (...args: unknown[]) => unknown
  readonly options: WorldOptions
}

export interface WorldControl {
  defineModules(entries: readonly (readonly [string, unknown])[]): void
  importModule(url: string): Promise<unknown>
}

const MAIN_EVENTS = ['Event', 'EventTarget', 'CustomEvent', 'ErrorEvent', 'MessageEvent', 'ProgressEvent', 'CloseEvent', 'PromiseRejectionEvent']

function forward(global: Record<PropertyKey, unknown>, membrane: Membrane, keys: Iterable<PropertyKey>): void {
  const window = membrane.window as Record<PropertyKey, unknown>
  for (const key of keys) {
    if (key === 'window' || key === 'self' || key === 'globalThis') continue
    if (Object.hasOwn(global, key) && !MAIN_EVENTS.includes(String(key))) continue
    Object.defineProperty(global, key, {
      get: () => window[key],
      set: (value: unknown) => void (window[key] = value),
      enumerable: false,
      configurable: true,
    })
  }
}

function mainKeys(main: MainSide['helper']): Set<PropertyKey> {
  const keys = new Set<PropertyKey>(main('keys') as PropertyKey[])
  for (let proto = main('proto') as object | null; proto; proto = Reflect.getPrototypeOf(proto)) {
    for (const key of Reflect.ownKeys(proto)) if (key !== 'constructor') keys.add(key)
  }
  return keys
}

export default function boot(natives: WorldNatives): WorldControl {
  const { host, options } = natives
  const membrane = new Membrane({ helper: natives.main, bridge: natives.bridge, enter: natives.enter }, options.mode)
  const window = membrane.window as { location?: { href?: string } }
  const global = globalThis as unknown as Record<PropertyKey, unknown>
  installWorldScope(globalThis, host, {
    ...(natives.backend && { backend: natives.backend }),
    backendPort: options.backendPort,
    url: () => String(window.location?.href ?? `${options.origin}/`),
    origin: options.origin,
    report: (error) => console.error(error),
  })
  for (const name of MAIN_EVENTS) delete global[name]
  for (const name of ['window', 'self']) Object.defineProperty(global, name, { value: membrane.window, enumerable: true, configurable: false, writable: false })
  forward(global, membrane, [...mainKeys(natives.main)].filter((key) => !(WORLD_OWN as readonly PropertyKey[]).includes(key)))
  const world = {
    mode: options.mode,
    exposeInMainWorld: (key: string, value: unknown): void => membrane.exposeInMainWorld(String(key), value),
    executeInMainWorld: ({ func, args = [] }: { func: (...args: unknown[]) => unknown; args?: unknown[] }): unknown => {
      if (typeof func !== 'function') throw new TypeError('executeInMainWorld: func is a function')
      const made = natives.mainFunction(Function.prototype.toString.call(func))
      const given = args.map((arg) => membrane.toMain(arg))
      return membrane.fromMain(membrane.inMain(() => Reflect.apply(made, undefined, given)))
    },
    importInMainWorld: (url: string): Promise<unknown> => Promise.resolve(membrane.fromMain(membrane.inMain(() => options.importInMain(String(url))))).then(() => undefined),
  }
  host.defineModule('acde:world', { world, default: world })
  return {
    defineModules(entries) {
      for (const [name, value] of entries) {
        const own = membrane.fromMain(value)
        host.defineModule(`acde:${name}`, { [name]: own, default: own })
      }
    },
    importModule: (url) => host.importModule(url),
  }
}
