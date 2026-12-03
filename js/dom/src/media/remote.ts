import { transport, type Header, type HttpEvent, type Target } from '../core/backend'
import { exchange, route } from '../core/net'
import type { AudioNative } from '../native'

export function remoteTarget(url: string): Target | null {
  if (!transport?.mediaRequest || !transport.mediaAccept) return null
  const routed = route(url, 'GET')
  return routed && 'target' in routed ? routed.target : null
}

export class RemoteLoad {
  readonly #native: AudioNative
  readonly #media: number
  readonly #url: string
  readonly #target: Target
  readonly #credentials: string
  readonly #exchanges = new Map<number, () => void>()
  #closed = false

  constructor(native: AudioNative, media: number, url: string, target: Target, credentials: string) {
    this.#native = native
    this.#media = media
    this.#url = url
    this.#target = target
    this.#credentials = credentials
  }

  readonly onRequest = (kind: number, request: number, from: number): void => {
    if (this.#closed) return
    if (kind === 1) {
      this.#exchanges.get(request)?.()
      this.#exchanges.delete(request)
      return
    }
    this.#start(request, from)
  }

  close(): void {
    this.#closed = true
    for (const stop of this.#exchanges.values()) stop()
    this.#exchanges.clear()
  }

  #start(request: number, from: number): void {
    const backend = transport
    if (!backend?.mediaRequest || !backend.mediaAccept) return this.#native.remoteFailed?.(this.#media, request, 'this page cannot stream media')
    let current: number | null = null
    const via = {
      request: (to: number | string, method: string, path: string, headers: Header[], _body: Uint8Array | null, onEvent: (event: HttpEvent) => void): number =>
        (current = backend.mediaRequest!(this.#media, request, to, method, path, headers, onEvent)),
      abort: (id: number): unknown => backend.abort(id),
    }
    const failed = (message: string): void => {
      this.#exchanges.delete(request)
      if (!this.#closed) this.#native.remoteFailed?.(this.#media, request, message)
    }
    let stop = (): void => {}
    stop = exchange(
      this.#target,
      { url: this.#url, method: 'GET', headers: [['range', `bytes=${from}-`]], body: null, redirect: 'follow', credentials: this.#credentials, mode: 'cors' },
      {
        head: (head) => {
          const problem = head.status < 200 || head.status > 299 ? `HTTP ${head.status}` : current === null ? 'the request has no connection' : backend.mediaAccept!(current)
          if (!problem) return
          stop()
          failed(problem)
        },
        chunk: () => {},
        end: () => void this.#exchanges.delete(request),
        error: failed,
      },
      'media',
      undefined,
      via,
    )
    this.#exchanges.set(request, stop)
  }
}
