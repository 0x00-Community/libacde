import { DOMException } from '../../core/exception'
import { fire, MessageEvent, type EventTarget } from '../../core/event'
import { host } from '../../core/host'
import { env } from '../env'

export interface Peer {
  send(data: Uint8Array): void
  origin(): string
  open(): boolean
  focus(): void
  up(): unknown
}

export interface PostOptions {
  readonly targetOrigin?: string
}

export function ownOrigin(): string {
  return env.opaqueOrigin ? 'null' : (host.parseUrl(env.url, null)?.origin ?? 'null')
}

export function deliver(target: EventTarget, origin: string, data: Uint8Array | null, source: unknown): void {
  let value: unknown
  try {
    value = data && host.deserialize(data)
  } catch {
    return void fire(target, new MessageEvent('messageerror', { origin, source }))
  }
  fire(target, new MessageEvent('message', { data: value, origin, source }))
}

export class RemoteWindow {
  readonly #peer: Peer

  constructor(peer: Peer) {
    this.#peer = peer
  }

  get window(): RemoteWindow {
    return this
  }

  get self(): RemoteWindow {
    return this
  }

  get frames(): RemoteWindow {
    return this
  }

  get parent(): unknown {
    return this.#peer.up()
  }

  get top(): unknown {
    const up = this.#peer.up()
    return up === this ? this : (up as { top?: unknown }).top
  }

  get closed(): boolean {
    return !this.#peer.open()
  }

  get length(): number {
    return 0
  }

  postMessage(message: unknown, options: string | PostOptions = {}, _transfer?: unknown): void {
    const target = typeof options === 'string' ? options : (options.targetOrigin ?? '/')
    const wanted = target === '/' ? ownOrigin() : target === '*' ? '*' : host.parseUrl(target, null)?.origin
    if (wanted === undefined) throw new DOMException(`'${target}' is not a valid target origin`, 'SyntaxError')
    const data = host.serialize(message)
    if (this.#peer.open() && (wanted === '*' || wanted === this.#peer.origin())) this.#peer.send(data)
  }

  focus(): void {
    this.#peer.focus()
  }

  blur(): void {}
}
