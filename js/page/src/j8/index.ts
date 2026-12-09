import type { AudioNative, BackendTransport, DomNative, GpuNative, IframesNative, StorageNative, WebglNative, WorkersNative } from '@acde/dom'
import type { ModuleNatives } from '../modules/index'
import type { SurfaceNatives } from '../native'
import start, { type PageNatives, type WebNatives } from '../worker'
import { bare } from '../primordials'
import { StructuredClone } from './clone'
import { nativeRegistry, reportingHost, type J8Host, type J8Tasks, Tasks } from './host'
import { pageWorkers } from './workers'

interface J8Natives extends ModuleNatives {
  readonly storage?: StorageNative
  readonly webgl?: WebglNative
  readonly gpu?: GpuNative
  readonly audio?: AudioNative
  readonly host: J8Host
  readonly tasks: J8Tasks
  readonly dom: DomNative
  readonly surface: SurfaceNatives
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly port?: J8Port
  readonly workers?: WorkersNative
  readonly iframes?: IframesNative
}

function own<T extends object>(natives: T): T {
  const methods = Object.getOwnPropertyNames(natives).map((name) => [name, (natives as Record<string, unknown>)[name]] as const)
  return bare(Object.fromEntries(methods.map(([name, f]) => [name, typeof f === 'function' ? f.bind(natives) : f])) as T)
}

const unconnected: WebNatives['port'] = { post: () => {}, onMessage: () => {} }

interface J8Port {
  post(bytes: Uint8Array): void
  onMessage(fn: (bytes: Uint8Array) => void): void
}

function cloningPort(port: J8Port): WebNatives['port'] {
  return {
    post: (message) => port.post(StructuredClone.serialize(message)),
    onMessage: (fn) => port.onMessage((bytes) => fn(StructuredClone.deserialize(bytes))),
  }
}

function webNatives(n: J8Natives, tasks: Tasks): PageNatives {
  const dom = own(n.dom)
  const host = bare({
    ...reportingHost(n.host, tasks, nativeRegistry(n.host), n.host.init().name),
    onTaskEnd: (fn: () => void) => {
      tasks.ended = fn
    },
    readSourceMap: (url: string) => n.host.readSourceMap?.(url) ?? null,
    readPage: () => n.host.readPage?.() ?? null,
  })
  return bare({
    ...n,
    host,
    port: n.port ? cloningPort(n.port) : unconnected,
    workers: n.workers && pageWorkers(n.workers),
    init: n.host.init(),
    env: n.host.env?.() ?? {},
    createDocument: (width, height, scale, look) => {
      if (!n.host.createDocument) throw new TypeError('this realm shows no document')
      n.host.createDocument(width, height, scale, { dark: look.dark })
      return bare({ ...dom })
    },
    beforeWait: () => n.tasks.ran(),
    end: () => n.tasks.end(),
  })
}

let booted = false

export default function boot(natives: J8Natives): void {
  if (booted) throw new TypeError('the page is already running')
  booted = true
  const tasks = new Tasks(natives.tasks, () => natives.host.now())
  const web = webNatives(natives, tasks)
  void tasks.run()
  start(web)
    .catch((error: unknown) => {
      const text = error instanceof Error ? (error.stack ?? error.message) : String(error)
      natives.host.print(2, `j8 page: ${text}`)
    })
    .finally(() => natives.tasks.close())
}
