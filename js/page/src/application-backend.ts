import type { HostNative } from '@acde/dom'
import { installCore } from '@acde/dom/core'
import { globals } from '../../dom/src/core/host'
import { Request, Response } from '../../dom/src/core/net'
import { Headers } from '../../dom/src/core/net/headers'
import { ReadableStream, WritableStream, TransformStream } from '../../dom/src/core/streams'

type WorkerExit = { readonly code: number | null; readonly signal: number | null }
type WorkerEvent = (kind: string, value: Uint8Array | string | number | null, signal?: number | null) => void
type Header = [string, string]

interface Info {
  readonly id: string
  readonly entry: string
  readonly packageRoot: string
  readonly dataDir: string
  readonly port: number
  readonly env: Record<string, string>
  readonly os: string
  readonly arch: string
  readonly pid: number
}

export interface ApplicationBackendNative {
  readonly info: Info
  ready(
    fetch: (id: number, method: string, path: string, headers: Header[], body: Uint8Array | number | null) => void,
    stop: () => void,
    cancel: (id: number) => void,
  ): void
  answerWith(answer: (line: string) => void): void
  replyHead(id: number, status: number, headers: Header[]): boolean
  replyChunk(id: number, bytes: Uint8Array): Promise<boolean>
  replyEnd(id: number): Promise<boolean>
  replyFailed(id: number): void
  readBody(id: number): Promise<Uint8Array | null>
  dropBody(id: number): void
  call(line: string): boolean
  exit(code: number): void
  spawnWorker(url: string, args: readonly string[], event: WorkerEvent): number
  writeWorker(pid: number, data: Uint8Array): Promise<void>
  closeWorkerInput(pid: number): void
  terminateWorker(pid: number): void
  readData(path: string): Promise<Uint8Array>
  writeData(path: string, bytes: Uint8Array): Promise<void>
  makeDataDirectory(path: string): Promise<void>
  listData(path: string): Promise<string[]>
}

interface AppModule {
  readonly default?: {
    fetch(request: Request): Response | Promise<Response>
    shutdown?(): void | Promise<void>
  }
}

export async function installApplicationBackend(host: HostNative, native: ApplicationBackendNative): Promise<void> {
  installCore(globalThis, host)
  globals(globalThis, { Headers, Request, Response, ReadableStream, WritableStream, TransformStream })
  const closing = new globalThis.AbortController()
  const info = Object.freeze({ ...native.info, env: Object.freeze(native.info.env) })
  let nextCall = 0
  const calls = new Map<number, { resolve: (value: unknown) => void; reject: (error: unknown) => void }>()
  const hostCall = (name: string, args: Record<string, unknown> = {}) => new Promise<unknown>((resolve, reject) => {
    const id = ++nextCall
    if (!native.call(JSON.stringify({ id, call: name, args }))) return reject(new Error('the host is unavailable'))
    calls.set(id, { resolve, reject })
  })
  const answer = (line: string) => {
    const { id, ok, value, error } = JSON.parse(line)
    const pending = calls.get(id)
    calls.delete(id)
    if (ok) pending?.resolve(value)
    else pending?.reject(Object.assign(new Error(error?.message), error))
  }
  const spawnWorker = (url: string | URL, args: readonly string[], options: {
    readonly stdout: (bytes: Uint8Array) => void
    readonly stderr?: (bytes: Uint8Array) => void
    readonly error?: (error: Error) => void
  }) => {
    let exited!: (result: WorkerExit) => void
    const exit = new Promise<WorkerExit>((resolve) => { exited = resolve })
    const pid = native.spawnWorker(String(url), args, (kind, value, signal) => {
      if (kind === 'stdout') options.stdout(value as Uint8Array)
      if (kind === 'stderr') options.stderr?.(value as Uint8Array)
      if (kind === 'error') options.error?.(new Error(String(value)))
      if (kind === 'exit') exited({ code: typeof value === 'number' ? value : null, signal: signal ?? null })
    })
    let waiting = Promise.resolve()
    let closed = false
    let queued = 0
    return Object.freeze({
      pid, exited: exit,
      write(bytes: Uint8Array): Promise<void> {
        if (closed) return Promise.reject(new Error('worker stdin is closed'))
        if (queued + bytes.length > 272 * 1024 * 1024) return Promise.reject(new Error('worker stdin is full; await pending writes'))
        queued += bytes.length
        const write = waiting.then(async () => {
          for (let offset = 0; offset < bytes.length; offset += 1024 * 1024) {
            await native.writeWorker(pid, bytes.subarray(offset, offset + 1024 * 1024))
          }
        })
        const settled = write.finally(() => { queued -= bytes.length })
        waiting = settled.catch(() => undefined)
        return settled
      },
      async closeStdin(): Promise<void> {
        closed = true
        await waiting
        native.closeWorkerInput(pid)
      },
      terminate(): void { native.terminateWorker(pid) },
    })
  }
  const data = Object.freeze({
    readFile: async (path: string) => native.readData(path),
    writeFile: async (path: string, bytes: Uint8Array) => native.writeData(path, bytes),
    mkdir: async (path: string) => native.makeDataDirectory(path),
    list: async (path = '.') => native.listData(path),
  })
  const active = new Map<number, AbortController>()
  let service: AppModule['default']
  const shutdown = (code = 0): void => {
    if (closing.signal.aborted) return
    closing.abort()
    for (const request of active.values()) request.abort()
    void Promise.resolve().then(() => service?.shutdown?.()).catch(console.error).finally(() => native.exit(code))
  }
  native.answerWith(answer)
  const api = Object.freeze({ info, signal: closing.signal, spawnWorker, call: hostCall, data, exit: shutdown })
  host.defineModule('acde:backend', { ...api, default: api })
  try {
    service = ((await import(info.entry)) as AppModule).default
    if (typeof service?.fetch !== 'function') throw new TypeError('application backend must default-export { fetch(request) }')
    const fetch = service.fetch.bind(service)
    native.ready((id, method, path, headers, body) => {
      const controller = new globalThis.AbortController()
      active.set(id, controller)
      let headed = false
      const streamed = typeof body === 'number' ? new ReadableStream<Uint8Array>({
        async pull(stream) {
          const piece = await native.readBody(id)
          if (piece === null) stream.close()
          else stream.enqueue(piece)
        },
        cancel() {
          native.dropBody(id)
        },
      }, { highWaterMark: 0 }) : body
      void Promise.resolve().then(async () => {
        const request = new Request(`http://localhost:${info.port}${path}`, { method, headers, body: streamed ?? undefined, duplex: 'half', signal: controller.signal })
        const response = await fetch(request)
        if (!(response instanceof Response)) throw new TypeError('application backend fetch must return a Response')
        headed = native.replyHead(id, response.status, [...response.headers])
        if (!headed) return
        if (response.body !== null && method !== 'HEAD') {
          const reader = response.body.getReader()
          let finished = false
          try {
            for (;;) {
              const part = await reader.read()
              if (part.done) { finished = true; break }
              for (let offset = 0; offset < part.value.length; offset += 1024 * 1024) {
                if (!await native.replyChunk(id, part.value.subarray(offset, offset + 1024 * 1024))) return
              }
            }
          } finally {
            if (!finished) void reader.cancel().catch(() => undefined)
          }
        }
        await native.replyEnd(id)
      }).catch(async (error) => {
        console.error(error)
        if (!headed && native.replyHead(id, 500, [])) await native.replyEnd(id)
        else native.replyFailed(id)
      }).finally(() => {
        active.delete(id)
        native.dropBody(id)
      })
    }, () => shutdown(0), (id) => active.get(id)?.abort())
  } catch (error) {
    console.error(error)
    native.exit(1)
  }
}
