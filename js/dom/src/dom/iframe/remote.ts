import { DOMException } from '../../core/exception'
import { fire, MessageEvent, type EventTarget } from '../../core/event'
import { host } from '../../core/host'
import { env } from '../env'

export interface Peer {
  send(data: Uint8Array, targetOrigin: string): void
  origin?(): string
  open(): boolean
  focus(): void
  up(): unknown
}

export interface PostOptions {
  readonly targetOrigin?: string
}

function ownOrigin(): string {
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
    const wanted = target === '/' || target === '*' ? target : host.parseUrl(target, null)?.href
    if (wanted === undefined) throw new DOMException(`'${target}' is not a valid target origin`, 'SyntaxError')
    const data = host.serialize(message)
    if (!this.#peer.open()) return
    if (!this.#peer.origin) return this.#peer.send(data, wanted)
    const named = wanted === '/' ? ownOrigin() : wanted === '*' ? '*' : host.parseUrl(wanted, null)?.origin
    if (named === '*' || named === this.#peer.origin()) this.#peer.send(data, wanted)
  }

  focus(): void {
    this.#peer.focus()
  }

  blur(): void {}
}
